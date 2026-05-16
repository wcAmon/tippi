use std::sync::Arc;

use serde::Serialize;
use serde_json::Value;

/// Where backend events go. Tauri desktop uses `TauriSink`; the future
/// headless web server will provide a WebSocket-backed sink. Payload shape
/// and event names are identical across sinks.
pub trait EventSink: Send + Sync {
    fn emit_value(&self, event: &str, payload: Value);
}

/// Serialize `payload` and forward to the sink. Mirrors `AppHandle::emit`'s
/// ergonomics so call sites stay one-liners.
pub fn emit<T: Serialize>(sink: &dyn EventSink, event: &str, payload: T) {
    let value = serde_json::to_value(payload).unwrap_or(Value::Null);
    sink.emit_value(event, value);
}

/// Production sink for the desktop app: forwards to Tauri's event bus.
pub struct TauriSink(pub tauri::AppHandle);

impl EventSink for TauriSink {
    fn emit_value(&self, event: &str, payload: Value) {
        use tauri::Emitter;
        let _ = self.0.emit(event, payload);
    }
}

/// Pre-boot / test default: drops events. Keeps `AppState` non-optional.
pub struct NoopSink;

impl EventSink for NoopSink {
    fn emit_value(&self, _event: &str, _payload: Value) {}
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    #[derive(Default)]
    struct CollectingSink {
        events: Mutex<Vec<(String, Value)>>,
    }
    impl EventSink for CollectingSink {
        fn emit_value(&self, event: &str, payload: Value) {
            self.events.lock().unwrap().push((event.to_string(), payload));
        }
    }

    #[test]
    fn emit_serializes_payload_and_forwards_event_name() {
        let sink = Arc::new(CollectingSink::default());
        let dynsink: Arc<dyn EventSink> = sink.clone();
        emit(dynsink.as_ref(), "mlx-log", "hello");
        emit(dynsink.as_ref(), "chat-turn", serde_json::json!({"id": "x"}));
        let got = sink.events.lock().unwrap().clone();
        assert_eq!(got[0].0, "mlx-log");
        assert_eq!(got[0].1, Value::String("hello".into()));
        assert_eq!(got[1].0, "chat-turn");
        assert_eq!(got[1].1, serde_json::json!({"id": "x"}));
    }
}
