use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use todoru_core::SseEvent;
use tokio::sync::broadcast;

#[derive(Clone, Default)]
pub struct EventHub {
    channels: Arc<Mutex<HashMap<String, broadcast::Sender<SseEvent>>>>,
}

impl EventHub {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn subscribe(&self, user_id: &str) -> broadcast::Receiver<SseEvent> {
        let mut map = self.channels.lock().expect("hub lock poisoned");
        if let Some(tx) = map.get(user_id) {
            return tx.subscribe();
        }
        let (tx, rx) = broadcast::channel(64);
        map.insert(user_id.to_string(), tx);
        rx
    }

    pub fn publish(&self, user_id: &str, event: SseEvent) {
        let mut map = self.channels.lock().expect("hub lock poisoned");
        if let Some(tx) = map.get(user_id) {
            // If no active listeners remain, prune empty channel to keep RAM near 0.
            if tx.receiver_count() == 0 {
                map.remove(user_id);
                return;
            }
            let _ = tx.send(event);
        }
    }
}
