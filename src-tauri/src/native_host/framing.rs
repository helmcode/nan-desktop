//! Native messaging framing: every message is a JSON payload preceded by
//! its length as a 4-byte unsigned integer in NATIVE byte order (Chrome's
//! wire format). The relay and the app speak the same framing over the
//! local IPC, so one codec serves both hops.
//!
//! Limits: Chrome refuses a host → Chrome message above 1 MiB
//! ([`MAX_TO_CHROME`]) and sends at most 64 MiB the other way
//! ([`MAX_FRAME`], also the cap of every IPC frame). A host → Chrome payload
//! above 1 MiB is split into `chunk` messages ([`payloads_for_chrome`]).

use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

use super::protocol;

/// Bytes of the length prefix.
pub const HEADER_LEN: usize = 4;
/// Largest payload Chrome accepts from a native host.
pub const MAX_TO_CHROME: usize = 1024 * 1024;
/// Largest payload Chrome sends to a native host; also the cap of every
/// frame on the app's IPC (a bigger length prefix closes the connection
/// before anything is allocated).
pub const MAX_FRAME: usize = 64 * 1024 * 1024;
/// Raw bytes per `chunk` message: base64 (4/3) plus the envelope stays
/// well under [`MAX_TO_CHROME`].
pub const CHUNK_RAW: usize = 512 * 1024;

/// A payload (or announced length) above the limit of its direction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TooLarge {
    pub len: usize,
    pub max: usize,
}

impl std::fmt::Display for TooLarge {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "frame of {} bytes exceeds {} bytes", self.len, self.max)
    }
}

impl std::error::Error for TooLarge {}

/// `payload` with its native-endian length prefix.
pub fn encode(payload: &[u8], max: usize) -> Result<Vec<u8>, TooLarge> {
    if payload.len() > max {
        return Err(TooLarge {
            len: payload.len(),
            max,
        });
    }
    let len = u32::try_from(payload.len()).map_err(|_| TooLarge {
        len: payload.len(),
        max,
    })?;
    let mut frame = Vec::with_capacity(HEADER_LEN + payload.len());
    frame.extend_from_slice(&len.to_ne_bytes());
    frame.extend_from_slice(payload);
    Ok(frame)
}

/// The payload length a prefix announces, refused above `max`.
pub fn decode_len(header: [u8; HEADER_LEN], max: usize) -> Result<usize, TooLarge> {
    let len = u32::from_ne_bytes(header) as usize;
    if len > max {
        return Err(TooLarge { len, max });
    }
    Ok(len)
}

/// Read one frame's payload. `Ok(None)` when the stream ends before a new
/// frame starts; a stream that ends inside a frame is an error. Reads that
/// return the frame in pieces (pipes, sockets) are reassembled.
pub async fn read_payload<R: AsyncRead + Unpin>(
    reader: &mut R,
    max: usize,
) -> std::io::Result<Option<Vec<u8>>> {
    let mut header = [0u8; HEADER_LEN];
    let mut filled = 0;
    while filled < HEADER_LEN {
        let read = reader.read(&mut header[filled..]).await?;
        if read == 0 {
            return if filled == 0 {
                Ok(None)
            } else {
                Err(std::io::ErrorKind::UnexpectedEof.into())
            };
        }
        filled += read;
    }
    let len = decode_len(header, max).map_err(std::io::Error::other)?;
    let mut payload = vec![0u8; len];
    reader.read_exact(&mut payload).await?;
    Ok(Some(payload))
}

/// Write one frame and flush it.
pub async fn write_payload<W: AsyncWrite + Unpin>(
    writer: &mut W,
    payload: &[u8],
    max: usize,
) -> std::io::Result<()> {
    let frame = encode(payload, max).map_err(std::io::Error::other)?;
    writer.write_all(&frame).await?;
    writer.flush().await
}

/// The payloads to send to Chrome for one message: the message itself when
/// it fits in [`MAX_TO_CHROME`], else `chunk` messages (`chunk_id`, `seq`
/// from 0, `last` on the final one) that the extension reassembles.
pub fn payloads_for_chrome(payload: Vec<u8>, chunk_id: &str) -> Vec<Vec<u8>> {
    if payload.len() <= MAX_TO_CHROME {
        return vec![payload];
    }
    let parts = payload.len().div_ceil(CHUNK_RAW);
    payload
        .chunks(CHUNK_RAW)
        .enumerate()
        .map(|(seq, part)| protocol::chunk_payload(chunk_id, seq as u32, seq + 1 == parts, part))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn block_on<F: std::future::Future>(future: F) -> F::Output {
        tauri::async_runtime::block_on(future)
    }

    #[test]
    fn the_prefix_is_the_native_endian_length() {
        let frame = encode(br#"{"a":1}"#, MAX_FRAME).unwrap();
        assert_eq!(&frame[..HEADER_LEN], &7u32.to_ne_bytes());
        assert_eq!(&frame[HEADER_LEN..], br#"{"a":1}"#);
        assert_eq!(decode_len(7u32.to_ne_bytes(), MAX_FRAME), Ok(7));
    }

    #[test]
    fn a_zero_length_frame_round_trips_as_an_empty_payload() {
        let frame = encode(b"", MAX_FRAME).unwrap();
        assert_eq!(frame, vec![0, 0, 0, 0]);
        let mut reader = &frame[..];
        let payload = block_on(read_payload(&mut reader, MAX_FRAME)).unwrap();
        assert_eq!(payload, Some(Vec::new()));
        // ...and the stream then ends cleanly.
        assert_eq!(
            block_on(read_payload(&mut reader, MAX_FRAME)).unwrap(),
            None
        );
    }

    #[test]
    fn a_frame_delivered_one_byte_at_a_time_is_reassembled() {
        let mut bytes = encode(b"first", MAX_FRAME).unwrap();
        bytes.extend(encode(b"second", MAX_FRAME).unwrap());
        let (payloads, ()) = block_on(async {
            // A 1-byte duplex buffer: every read returns a single byte.
            let (mut writer, mut reader) = tokio::io::duplex(1);
            let write = async move {
                writer.write_all(&bytes).await.unwrap();
            };
            let read = async move {
                let mut out = Vec::new();
                while let Some(p) = read_payload(&mut reader, MAX_FRAME).await.unwrap() {
                    out.push(p);
                }
                out
            };
            let (out, ()) = futures_util::future::join(read, write).await;
            (out, ())
        });
        assert_eq!(payloads, vec![b"first".to_vec(), b"second".to_vec()]);
    }

    #[test]
    fn a_stream_cut_inside_a_frame_is_an_error_not_a_clean_end() {
        let frame = encode(b"truncated", MAX_FRAME).unwrap();
        for cut in [2, HEADER_LEN + 3] {
            let mut reader = &frame[..cut];
            let err = block_on(read_payload(&mut reader, MAX_FRAME)).unwrap_err();
            assert_eq!(
                err.kind(),
                std::io::ErrorKind::UnexpectedEof,
                "cut at {cut}"
            );
        }
    }

    #[test]
    fn lengths_above_the_limit_are_refused_before_allocating() {
        assert_eq!(
            encode(&vec![0u8; MAX_TO_CHROME + 1], MAX_TO_CHROME),
            Err(TooLarge {
                len: MAX_TO_CHROME + 1,
                max: MAX_TO_CHROME
            })
        );
        assert!(encode(&vec![0u8; MAX_TO_CHROME], MAX_TO_CHROME).is_ok());
        let huge = u32::MAX.to_ne_bytes();
        assert!(decode_len(huge, MAX_FRAME).is_err());
        let mut reader = &huge[..];
        let err = block_on(read_payload(&mut reader, MAX_FRAME)).unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::Other);
    }

    #[test]
    fn write_payload_refuses_a_payload_above_the_limit() {
        let mut out = Vec::new();
        let err = block_on(write_payload(&mut out, &[1, 2, 3], 2)).unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::Other);
        assert!(out.is_empty(), "nothing is written");
        block_on(write_payload(&mut out, &[1, 2], 2)).unwrap();
        assert_eq!(out, encode(&[1, 2], 2).unwrap());
    }

    #[test]
    fn a_message_that_fits_goes_to_chrome_unchanged() {
        let payload = vec![b'x'; MAX_TO_CHROME];
        assert_eq!(payloads_for_chrome(payload.clone(), "c1"), vec![payload]);
    }

    #[test]
    fn a_message_above_one_mib_is_chunked_and_every_chunk_fits() {
        let payload: Vec<u8> = (0..(MAX_TO_CHROME * 2 + 17))
            .map(|i| (i % 251) as u8)
            .collect();
        let parts = payloads_for_chrome(payload.clone(), "c7");
        assert_eq!(parts.len(), payload.len().div_ceil(CHUNK_RAW));
        let mut chunks = protocol::Reassembler::default();
        let mut whole = None;
        for (i, part) in parts.iter().enumerate() {
            assert!(
                part.len() <= MAX_TO_CHROME,
                "chunk {i} is {} bytes",
                part.len()
            );
            let message = protocol::decode(part).unwrap();
            let protocol::Body::Chunk {
                id,
                seq,
                last,
                data,
            } = message.body
            else {
                panic!("not a chunk");
            };
            assert_eq!(
                (id.as_str(), seq as usize, last),
                ("c7", i, i + 1 == parts.len())
            );
            whole = chunks.push(&id, seq, last, &data).unwrap();
        }
        assert_eq!(whole, Some(payload));
    }
}
