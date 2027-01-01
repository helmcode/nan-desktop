//! The app's language, sent to every server as `Accept-Language` so that
//! what it writes for the user (a question, its options) can come in it.

use std::collections::HashMap;
use std::sync::{Arc, PoisonError, RwLock};

use futures_util::stream::BoxStream;
use reqwest::header::{ACCEPT_LANGUAGE, HeaderMap, HeaderName, HeaderValue};
use rmcp::model::ClientJsonRpcMessage;
use rmcp::transport::streamable_http_client::{
    SseError, StreamableHttpClient, StreamableHttpError, StreamableHttpPostResponse,
    StreamableHttpResponseLimits,
};
use sse_stream::Sse;

/// Longest language tag taken.
const MAX_TAG: usize = 35;

/// The app's language. Its clones share it, so an open session follows a
/// change. Nothing is sent until it is set.
#[derive(Debug, Clone, Default)]
pub struct Language(Arc<RwLock<Option<HeaderValue>>>);

impl Language {
    /// Use the language `tag` names, such as `es`. What does not look like a
    /// language tag is ignored.
    pub fn set(&self, tag: &str) {
        let valid = (1..=MAX_TAG).contains(&tag.len())
            && tag
                .split('-')
                .all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_alphanumeric()));
        if let (true, Ok(value)) = (valid, HeaderValue::from_str(tag)) {
            *self.0.write().unwrap_or_else(PoisonError::into_inner) = Some(value);
        }
    }

    fn get(&self) -> Option<HeaderValue> {
        self.0
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// `headers` with the language, unless the user gave the connector an
    /// `Accept-Language` of its own.
    pub fn in_headers(&self, mut headers: HeaderMap) -> HeaderMap {
        if let Some(language) = self.get() {
            headers.entry(ACCEPT_LANGUAGE).or_insert(language);
        }
        headers
    }

    fn in_map(
        &self,
        mut headers: HashMap<HeaderName, HeaderValue>,
    ) -> HashMap<HeaderName, HeaderValue> {
        if let Some(language) = self.get() {
            headers.entry(ACCEPT_LANGUAGE).or_insert(language);
        }
        headers
    }
}

/// An HTTP client that adds the language to every request of a session.
#[derive(Clone)]
pub struct Localized<C> {
    pub client: C,
    pub language: Language,
}

impl<C: StreamableHttpClient + Sync> StreamableHttpClient for Localized<C> {
    type Error = C::Error;

    fn post_message(
        &self,
        uri: Arc<str>,
        message: ClientJsonRpcMessage,
        session_id: Option<Arc<str>>,
        auth_header: Option<String>,
        custom_headers: HashMap<HeaderName, HeaderValue>,
    ) -> impl Future<Output = Result<StreamableHttpPostResponse, StreamableHttpError<Self::Error>>>
    + Send
    + '_ {
        let headers = self.language.in_map(custom_headers);
        self.client
            .post_message(uri, message, session_id, auth_header, headers)
    }

    fn post_message_with_max_sse_event_size(
        &self,
        uri: Arc<str>,
        message: ClientJsonRpcMessage,
        session_id: Option<Arc<str>>,
        auth_header: Option<String>,
        custom_headers: HashMap<HeaderName, HeaderValue>,
        max_sse_event_size: usize,
    ) -> impl Future<Output = Result<StreamableHttpPostResponse, StreamableHttpError<Self::Error>>>
    + Send
    + '_ {
        let headers = self.language.in_map(custom_headers);
        self.client.post_message_with_max_sse_event_size(
            uri,
            message,
            session_id,
            auth_header,
            headers,
            max_sse_event_size,
        )
    }

    fn post_message_with_response_limits(
        &self,
        uri: Arc<str>,
        message: ClientJsonRpcMessage,
        session_id: Option<Arc<str>>,
        auth_header: Option<String>,
        custom_headers: HashMap<HeaderName, HeaderValue>,
        limits: StreamableHttpResponseLimits,
    ) -> impl Future<Output = Result<StreamableHttpPostResponse, StreamableHttpError<Self::Error>>>
    + Send
    + '_ {
        let headers = self.language.in_map(custom_headers);
        self.client.post_message_with_response_limits(
            uri,
            message,
            session_id,
            auth_header,
            headers,
            limits,
        )
    }

    fn delete_session(
        &self,
        uri: Arc<str>,
        session_id: Arc<str>,
        auth_header: Option<String>,
        custom_headers: HashMap<HeaderName, HeaderValue>,
    ) -> impl Future<Output = Result<(), StreamableHttpError<Self::Error>>> + Send + '_ {
        let headers = self.language.in_map(custom_headers);
        self.client
            .delete_session(uri, session_id, auth_header, headers)
    }

    fn get_stream(
        &self,
        uri: Arc<str>,
        session_id: Option<Arc<str>>,
        last_event_id: Option<String>,
        auth_header: Option<String>,
        custom_headers: HashMap<HeaderName, HeaderValue>,
    ) -> impl Future<
        Output = Result<
            BoxStream<'static, Result<Sse, SseError>>,
            StreamableHttpError<Self::Error>,
        >,
    > + Send
    + '_ {
        let headers = self.language.in_map(custom_headers);
        self.client
            .get_stream(uri, session_id, last_event_id, auth_header, headers)
    }

    fn get_stream_with_max_sse_event_size(
        &self,
        uri: Arc<str>,
        session_id: Option<Arc<str>>,
        last_event_id: Option<String>,
        auth_header: Option<String>,
        custom_headers: HashMap<HeaderName, HeaderValue>,
        max_sse_event_size: usize,
    ) -> impl Future<
        Output = Result<
            BoxStream<'static, Result<Sse, SseError>>,
            StreamableHttpError<Self::Error>,
        >,
    > + Send
    + '_ {
        let headers = self.language.in_map(custom_headers);
        self.client.get_stream_with_max_sse_event_size(
            uri,
            session_id,
            last_event_id,
            auth_header,
            headers,
            max_sse_event_size,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_language_tag_is_taken() {
        let language = Language::default();
        for tag in ["", "-", "es-", "es, en", "es\r\nx: y", &"a".repeat(36)] {
            language.set(tag);
            assert_eq!(language.get(), None, "{tag:?}");
        }
        language.set("es-419");
        assert_eq!(language.get().unwrap(), "es-419");
        language.set("not a tag");
        assert_eq!(language.get().unwrap(), "es-419");
    }
}
