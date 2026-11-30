//! Typed events: values one system sends and other systems read later.
//!
//! Events of one type live in an [`Events`] resource. Each event gets a
//! sequence number, and every consumer keeps its own [`EventCursor`] recording
//! the next number it has not seen, so any number of consumers can read the
//! same event without taking it from one another.
//!
//! **Lifetime.** `Events` keeps two buffers. [`Events::update`] discards the
//! older buffer and turns the newer one into the older one, so an event
//! survives exactly two updates. A consumer that reads at least once between
//! updates sees every event exactly once; one that falls further behind
//! misses the events that expired.

use std::marker::PhantomData;

/// All live events of type `E`.
#[derive(Debug)]
pub struct Events<E> {
    old: Vec<E>,
    new: Vec<E>,
    // Sequence number of the first event in each buffer.
    old_start: u64,
    new_start: u64,
}

impl<E> Default for Events<E> {
    fn default() -> Self {
        Self {
            old: Vec::new(),
            new: Vec::new(),
            old_start: 0,
            new_start: 0,
        }
    }
}

impl<E> Events<E> {
    /// Creates an empty queue.
    pub fn new() -> Self {
        Self::default()
    }

    /// Appends an event.
    pub fn send(&mut self, event: E) {
        self.new.push(event);
    }

    /// Total number of events ever sent, which is the next sequence number.
    pub fn total_sent(&self) -> u64 {
        self.new_start + self.new.len() as u64
    }

    /// Starts a new generation: events sent before the previous update expire.
    pub fn update(&mut self) {
        let total = self.total_sent();
        self.old = std::mem::take(&mut self.new);
        self.old_start = self.new_start;
        self.new_start = total;
    }

    /// Discards every event immediately.
    pub fn clear(&mut self) {
        let total = self.total_sent();
        self.old.clear();
        self.new.clear();
        self.old_start = total;
        self.new_start = total;
    }

    /// Number of events still alive.
    pub fn len(&self) -> usize {
        self.old.len() + self.new.len()
    }

    /// Whether no events are alive.
    pub fn is_empty(&self) -> bool {
        self.old.is_empty() && self.new.is_empty()
    }

    /// Every live event, oldest first, without affecting any cursor.
    pub fn iter(&self) -> impl Iterator<Item = &E> {
        self.old.iter().chain(self.new.iter())
    }

    /// Returns the events this cursor has not seen and marks them as seen.
    ///
    /// The cursor advances immediately, even if the iterator is dropped early.
    pub fn read(&self, cursor: &mut EventCursor<E>) -> impl Iterator<Item = &E> {
        // Events that expired before the cursor reached them are skipped.
        let from = cursor.next.max(self.old_start);
        cursor.next = self.total_sent();
        let old_skip = from
            .saturating_sub(self.old_start)
            .min(self.old.len() as u64);
        let new_skip = from
            .saturating_sub(self.new_start)
            .min(self.new.len() as u64);
        self.old[old_skip as usize..]
            .iter()
            .chain(self.new[new_skip as usize..].iter())
    }

    /// A cursor that will only see events sent after this call.
    pub fn cursor_at_end(&self) -> EventCursor<E> {
        EventCursor {
            next: self.total_sent(),
            marker: PhantomData,
        }
    }
}

/// One consumer's position in an [`Events`] queue.
///
/// A new cursor starts at the beginning, so its first read returns every
/// event that is still alive.
#[derive(Debug)]
pub struct EventCursor<E> {
    next: u64,
    // fn() -> E ties the cursor to the event type without owning an `E`.
    marker: PhantomData<fn() -> E>,
}

impl<E> EventCursor<E> {
    /// Creates a cursor positioned before the first event.
    pub fn new() -> Self {
        Self::default()
    }
}

impl<E> Default for EventCursor<E> {
    fn default() -> Self {
        Self {
            next: 0,
            marker: PhantomData,
        }
    }
}

impl<E> Clone for EventCursor<E> {
    fn clone(&self) -> Self {
        Self {
            next: self.next,
            marker: PhantomData,
        }
    }
}
