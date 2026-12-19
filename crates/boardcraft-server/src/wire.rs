//! The small request surface shared by the HTTP loop and the GraphQL resolver.
//!
//! The server's existing operations parse a method, path, headers and a bounded
//! body. GraphQL calls the same operations, so both transports hand them this
//! trait instead of `tiny_http::Request`. That keeps one owner of authorization,
//! validation, store writes and acknowledgment.

use tiny_http::{Header, Method, Request};

pub(crate) trait WireRequest {
    fn method(&self) -> &Method;
    fn url(&self) -> &str;
    fn headers(&self) -> &[Header];
    fn body_length(&self) -> Option<usize>;
    fn read_limited(&mut self, limit: u64) -> Result<Vec<u8>, u16>;
}

impl WireRequest for Request {
    fn method(&self) -> &Method {
        Request::method(self)
    }

    fn url(&self) -> &str {
        Request::url(self)
    }

    fn headers(&self) -> &[Header] {
        Request::headers(self)
    }

    fn body_length(&self) -> Option<usize> {
        Request::body_length(self)
    }

    fn read_limited(&mut self, limit: u64) -> Result<Vec<u8>, u16> {
        if self.body_length().is_some_and(|len| len as u64 > limit) {
            return Err(413);
        }
        let mut body = Vec::new();
        use std::io::Read as _;
        self.as_reader()
            .take(limit)
            .read_to_end(&mut body)
            .map_err(|_| 400u16)?;
        Ok(body)
    }
}

/// A buffered operation request built by a GraphQL resolver.
pub(crate) struct BufferedRequest {
    method: Method,
    url: String,
    headers: Vec<Header>,
    body: Vec<u8>,
}

impl BufferedRequest {
    pub(crate) fn get(url: impl Into<String>) -> Self {
        Self::new(Method::Get, url)
    }

    pub(crate) fn post(url: impl Into<String>) -> Self {
        Self::new(Method::Post, url)
    }

    pub(crate) fn put(url: impl Into<String>) -> Self {
        Self::new(Method::Put, url)
    }

    pub(crate) fn delete(url: impl Into<String>) -> Self {
        Self::new(Method::Delete, url)
    }

    fn new(method: Method, url: impl Into<String>) -> Self {
        Self {
            method,
            url: url.into(),
            headers: Vec::new(),
            body: Vec::new(),
        }
    }

    /// Carry one JSON operation body. The existing handlers read the same
    /// `Content-Type` check, so the frame the HTTP routes accept is unchanged.
    pub(crate) fn json(mut self, value: &serde_json::Value) -> Result<Self, u16> {
        self.headers
            .push(Header::from_bytes("Content-Type", "application/json").map_err(|_| 500u16)?);
        self.body = serde_json::to_vec(value).map_err(|_| 400u16)?;
        Ok(self)
    }

    pub(crate) fn json_text(mut self, text: &str) -> Result<Self, u16> {
        self.headers
            .push(Header::from_bytes("Content-Type", "application/json").map_err(|_| 500u16)?);
        self.body = text.as_bytes().to_vec();
        Ok(self)
    }
}

impl WireRequest for BufferedRequest {
    fn method(&self) -> &Method {
        &self.method
    }

    fn url(&self) -> &str {
        &self.url
    }

    fn headers(&self) -> &[Header] {
        &self.headers
    }

    fn body_length(&self) -> Option<usize> {
        Some(self.body.len())
    }

    fn read_limited(&mut self, limit: u64) -> Result<Vec<u8>, u16> {
        if self.body.len() as u64 > limit {
            return Err(413);
        }
        Ok(std::mem::take(&mut self.body))
    }
}
