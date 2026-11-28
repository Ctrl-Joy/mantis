//! Incremental Server-Sent Events parser (used by Anthropic and Gemini streaming).

use bytes::Bytes;
use futures::stream::{BoxStream, Stream, StreamExt};
use std::collections::VecDeque;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SseEvent {
    pub event: Option<String>,
    pub data: String,
}

/// Push-based parser: feed text chunks, get complete events.
#[derive(Debug, Default)]
pub struct SseParser {
    buf: String,
}

impl SseParser {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn push(&mut self, chunk: &str) -> Vec<SseEvent> {
        self.buf.push_str(&chunk.replace("\r\n", "\n").replace('\r', "\n"));
        let mut out = Vec::new();
        while let Some(idx) = self.buf.find("\n\n") {
            let block: String = self.buf[..idx].to_string();
            self.buf.drain(..idx + 2);
            if let Some(ev) = parse_block(&block) {
                out.push(ev);
            }
        }
        out
    }
    pub fn finish(&mut self) -> Option<SseEvent> {
        let block = std::mem::take(&mut self.buf);
        parse_block(block.trim_end_matches('\n'))
    }
}

fn parse_block(block: &str) -> Option<SseEvent> {
    let mut event = None;
    let mut data: Vec<&str> = Vec::new();
    for line in block.lines() {
        if line.is_empty() || line.starts_with(':') {
            continue;
        }
        let (field, value) = match line.find(':') {
            Some(i) => (&line[..i], line[i + 1..].strip_prefix(' ').unwrap_or(&line[i + 1..])),
            None => (line, ""),
        };
        match field {
            "event" => event = Some(value.to_string()),
            "data" => data.push(value),
            _ => {}
        }
    }
    if event.is_none() && data.is_empty() {
        return None;
    }
    Some(SseEvent { event, data: data.join("\n") })
}

/// Turn a byte stream into a stream of SSE events.
pub fn sse_stream<S, E>(bytes: S) -> BoxStream<'static, Result<SseEvent, String>>
where
    S: Stream<Item = Result<Bytes, E>> + Send + 'static,
    E: std::fmt::Display + Send + 'static,
{
    struct St<S> {
        inner: S,
        parser: SseParser,
        pending: VecDeque<SseEvent>,
        utf8_carry: Vec<u8>,
        done: bool,
    }
    let st = St { inner: Box::pin(bytes), parser: SseParser::new(), pending: VecDeque::new(), utf8_carry: Vec::new(), done: false };
    futures::stream::unfold(st, |mut st| async move {
        loop {
            if let Some(ev) = st.pending.pop_front() {
                return Some((Ok(ev), st));
            }
            if st.done {
                return None;
            }
            match st.inner.next().await {
                Some(Ok(b)) => {
                    st.utf8_carry.extend_from_slice(&b);
                    // Only decode up to the last complete UTF-8 sequence.
                    let valid = match std::str::from_utf8(&st.utf8_carry) {
                        Ok(_) => st.utf8_carry.len(),
                        Err(e) => e.valid_up_to(),
                    };
                    let text = String::from_utf8_lossy(&st.utf8_carry[..valid]).to_string();
                    st.utf8_carry.drain(..valid);
                    st.pending.extend(st.parser.push(&text));
                }
                Some(Err(e)) => {
                    st.done = true;
                    return Some((Err(format!("stream read error: {e}")), st));
                }
                None => {
                    st.done = true;
                    if let Some(ev) = st.parser.finish() {
                        st.pending.push_back(ev);
                    }
                }
            }
        }
    })
    .boxed()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_split_events() {
        let mut p = SseParser::new();
        assert!(p.push("event: a\ndata: {\"x\"").is_empty());
        let evs = p.push(":1}\n\nevent: b\r\ndata: 2\r\n\r\n: comment\n\n");
        assert_eq!(evs.len(), 2);
        assert_eq!(evs[0], SseEvent { event: Some("a".into()), data: "{\"x\":1}".into() });
        assert_eq!(evs[1].data, "2");
        assert!(p.push("data: tail").is_empty());
        assert_eq!(p.finish().unwrap().data, "tail");
    }

    #[tokio::test]
    async fn stream_handles_multibyte_boundaries() {
        let text = "data: héllo\n\n".as_bytes().to_vec();
        let (a, b) = text.split_at(8); // splits inside 'é'
        let chunks: Vec<Result<Bytes, String>> = vec![Ok(Bytes::from(a.to_vec())), Ok(Bytes::from(b.to_vec()))];
        let evs: Vec<_> = sse_stream(futures::stream::iter(chunks)).collect().await;
        assert_eq!(evs.len(), 1);
        assert_eq!(evs[0].as_ref().unwrap().data, "héllo");
    }
}
