//! Native host transport to the Chrome extension (SPEC §4.1, phase F1).
//!
//! Chrome launches this same executable as a native messaging host (D01:
//! no extra binary); that relay process (`relay`) forwards framed messages
//! to the ONE IPC server inside the running app (`ipc`, D03), which
//! authenticates it with a per-launch token (D02). `host_manifest` keeps
//! Chrome's host manifest pointing at this executable.
//!
//! F1 is transport only: handshake, keepalive, status. The browser tools
//! that use it arrive in F2.

pub mod framing;
pub mod protocol;
