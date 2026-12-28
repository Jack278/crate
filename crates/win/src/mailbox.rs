//! Handing results from background threads to a window.

use std::sync::mpsc::{channel, Receiver, Sender};

use crate::window::Poster;

/// The sending end. Clone it into as many threads as needed.
pub struct Mail<T> {
    send: Sender<T>,
    poster: Poster,
    value: usize,
}

impl<T> Clone for Mail<T> {
    fn clone(&self) -> Self {
        Self {
            send: self.send.clone(),
            poster: self.poster,
            value: self.value,
        }
    }
}

impl<T> Mail<T> {
    /// Queue an item and wake the window with `Message::Posted(value)`.
    pub fn send(&self, item: T) {
        if self.send.send(item).is_ok() {
            self.poster.post(self.value);
        }
    }
}

/// `value` is what the window sees in `Message::Posted`. It should then empty
/// the receiver with `try_iter`.
pub fn mailbox<T>(poster: Poster, value: usize) -> (Mail<T>, Receiver<T>) {
    let (send, receive) = channel();
    (
        Mail {
            send,
            poster,
            value,
        },
        receive,
    )
}
