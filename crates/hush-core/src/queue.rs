//! The playback queue. It only decides what plays next and doesn't handle audio.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Repeat {
    #[default]
    Off,
    All,
    One,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Item {
    /// The item's place in the original order, used when shuffle is turned off.
    order: u64,
    track_id: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Queue {
    /// In the order they will play.
    items: Vec<Item>,
    current: Option<usize>,
    shuffle: bool,
    repeat: Repeat,
}

impl Queue {
    /// Replaces the queue and selects the song at `start`. Keeps the shuffle and repeat settings.
    pub fn set(&mut self, track_ids: Vec<String>, start: usize) {
        self.items = (0..)
            .zip(track_ids)
            .map(|(order, track_id)| Item { order, track_id })
            .collect();
        self.current = match self.items.len() {
            0 => None,
            len => Some(start.min(len - 1)),
        };
        if self.shuffle {
            self.shuffle_items();
        }
    }

    pub fn current(&self) -> Option<&str> {
        self.current
            .and_then(|i| self.items.get(i))
            .map(|item| item.track_id.as_str())
    }

    pub fn current_index(&self) -> Option<usize> {
        self.current
    }

    pub fn track_ids(&self) -> impl Iterator<Item = &str> {
        self.items.iter().map(|item| item.track_id.as_str())
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    pub fn shuffle(&self) -> bool {
        self.shuffle
    }

    pub fn repeat(&self) -> Repeat {
        self.repeat
    }

    pub fn set_repeat(&mut self, repeat: Repeat) {
        self.repeat = repeat;
    }

    /// Selects a position in the play order.
    pub fn jump_to(&mut self, index: usize) -> Option<&str> {
        if index < self.items.len() {
            self.current = Some(index);
            self.current()
        } else {
            None
        }
    }

    /// Moves to the next song, or returns `None` at the end. "Repeat one" only applies when a
    /// song finishes by itself, so the Next button still works.
    pub fn advance(&mut self, song_finished: bool) -> Option<&str> {
        let current = self.current?;
        if !(song_finished && self.repeat == Repeat::One) {
            if current + 1 < self.items.len() {
                self.current = Some(current + 1);
            } else if self.repeat == Repeat::All {
                self.current = Some(0);
            } else {
                return None;
            }
        }
        self.current()
    }

    /// Moves to the previous song. Stays on the first song unless "repeat all" is on.
    pub fn go_back(&mut self) -> Option<&str> {
        let current = self.current?;
        if current > 0 {
            self.current = Some(current - 1);
        } else if self.repeat == Repeat::All {
            self.current = Some(self.items.len() - 1);
        }
        self.current()
    }

    /// Turning shuffle on keeps the current song and shuffles the rest. Turning it off restores
    /// the original order without changing the current song.
    pub fn set_shuffle(&mut self, shuffle: bool) {
        if shuffle == self.shuffle {
            return;
        }
        self.shuffle = shuffle;
        if shuffle {
            self.shuffle_items();
        } else {
            let current = self.current.map(|i| self.items[i].order);
            self.items.sort_by_key(|item| item.order);
            self.current =
                current.and_then(|order| self.items.iter().position(|item| item.order == order));
        }
    }

    /// Adds a song right after the current one, or to the end of the queue. If the queue is
    /// empty, the song is selected.
    pub fn add(&mut self, track_id: String, play_next: bool) {
        let index = match self.current {
            Some(current) if play_next => current + 1,
            _ => self.items.len(),
        };
        // Make room in the original order too, so the song stays in place if shuffle is
        // turned off.
        let order = match self.current {
            Some(current) if play_next => self.items[current].order + 1,
            _ => self.items.iter().map(|i| i.order + 1).max().unwrap_or(0),
        };
        for item in &mut self.items {
            if item.order >= order {
                item.order += 1;
            }
        }
        self.items.insert(index, Item { order, track_id });
        self.current.get_or_insert(0);
    }

    /// Removes one position. Returns true if it was the current song.
    pub fn remove_at(&mut self, index: usize) -> bool {
        if index >= self.items.len() {
            return false;
        }
        self.items.remove(index);
        match self.current {
            Some(current) if index < current => {
                self.current = Some(current - 1);
                false
            }
            Some(current) if index == current => {
                // The next song moves into this position.
                self.current = match self.items.len() {
                    0 => None,
                    len => Some(current.min(len - 1)),
                };
                true
            }
            _ => false,
        }
    }

    /// Keeps only songs that pass `keep`. Returns true if the current song was removed.
    pub fn retain(&mut self, keep: impl Fn(&str) -> bool) -> bool {
        let mut removed_current = false;
        for index in (0..self.items.len()).rev() {
            if !keep(&self.items[index].track_id) {
                removed_current |= self.remove_at(index);
            }
        }
        removed_current
    }

    /// Fixes a saved queue if its current position isn't valid.
    pub fn repair(&mut self) {
        self.current = match (self.current, self.items.len()) {
            (_, 0) => None,
            (Some(current), len) if current < len => Some(current),
            _ => Some(0),
        };
    }

    fn shuffle_items(&mut self) {
        let Some(current) = self.current else { return };
        self.items.swap(0, current);
        self.current = Some(0);
        // Fisher-Yates shuffle. Random v4 UUIDs are good enough for music.
        for i in (2..self.items.len()).rev() {
            let random = uuid::Uuid::new_v4().as_u128() as u64 as usize;
            self.items.swap(i, 1 + random % i);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn queue(ids: &[&str], start: usize) -> Queue {
        let mut queue = Queue::default();
        queue.set(ids.iter().map(|id| id.to_string()).collect(), start);
        queue
    }

    fn ids(queue: &Queue) -> Vec<&str> {
        queue.track_ids().collect()
    }

    #[test]
    fn moves_through_the_queue() {
        let mut q = queue(&["a", "b", "c"], 1);
        assert_eq!(q.advance(true), Some("c"));
        assert_eq!(q.advance(true), None);
        assert_eq!(q.current(), Some("c"));
        assert_eq!(q.go_back(), Some("b"));
        assert_eq!(q.go_back(), Some("a"));
        assert_eq!(q.go_back(), Some("a"));
        assert_eq!(q.jump_to(2), Some("c"));
        assert_eq!(q.jump_to(3), None);
    }

    #[test]
    fn repeat_modes_work() {
        let mut q = queue(&["a", "b"], 1);
        q.set_repeat(Repeat::All);
        assert_eq!(q.advance(true), Some("a"));
        assert_eq!(q.go_back(), Some("b"));
        q.set_repeat(Repeat::One);
        assert_eq!(q.advance(true), Some("b"));
        assert_eq!(q.advance(false), None);
        assert_eq!(q.go_back(), Some("a"));
        assert_eq!(q.advance(false), Some("b"));
    }

    #[test]
    fn shuffle_keeps_every_song_and_can_be_undone() {
        // The same song appears twice, and the second copy is playing.
        let original = ["a", "b", "c", "a", "d", "e"];
        let mut q = queue(&original, 3);
        q.set_shuffle(true);
        assert_eq!((q.current_index(), q.current()), (Some(0), Some("a")));
        let mut sorted = ids(&q);
        sorted.sort_unstable();
        assert_eq!(sorted, ["a", "a", "b", "c", "d", "e"]);

        q.set_shuffle(false);
        assert_eq!(ids(&q), original);
        assert_eq!(q.current_index(), Some(3));
    }

    #[test]
    fn shuffle_changes_the_order() {
        let many: Vec<String> = (0..100).map(|n| n.to_string()).collect();
        let mut q = Queue::default();
        q.set_shuffle(true);
        q.set(many.clone(), 10);
        assert_eq!(q.current(), Some("10"));
        assert_ne!(ids(&q)[1..], many[1..]);
    }

    #[test]
    fn songs_can_be_added() {
        let mut q = queue(&["a", "b"], 0);
        q.add("next".into(), true);
        q.add("last".into(), false);
        assert_eq!(ids(&q), ["a", "next", "b", "last"]);
        q.set_shuffle(true);
        q.set_shuffle(false);
        assert_eq!(ids(&q), ["a", "next", "b", "last"]);

        let mut empty = Queue::default();
        empty.add("only".into(), true);
        assert_eq!(empty.current(), Some("only"));
    }

    #[test]
    fn removing_songs_keeps_the_right_one_selected() {
        let mut q = queue(&["a", "b", "c", "b"], 2);
        assert!(!q.remove_at(0));
        assert_eq!(q.current(), Some("c"));
        assert!(!q.retain(|id| id != "b"));
        assert_eq!((ids(&q), q.current()), (vec!["c"], Some("c")));
        assert!(q.retain(|_| false));
        assert_eq!((q.len(), q.current()), (0, None));
        assert!(!q.remove_at(0));

        let mut q = queue(&["a", "b", "c"], 1);
        assert!(q.retain(|id| id != "b"));
        assert_eq!(q.current(), Some("c"));
    }

    #[test]
    fn repairs_a_damaged_queue() {
        let mut q = queue(&["a", "b"], 1);
        q.current = Some(9);
        q.repair();
        assert_eq!(q.current(), Some("a"));
        q.items.clear();
        q.repair();
        assert_eq!(q.current(), None);
    }
}
