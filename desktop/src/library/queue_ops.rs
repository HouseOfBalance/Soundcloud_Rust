//! Pure queue math shared by the Queue page, the Now Playing "Up Next" panel and "Play next".
//!
//! Every mutation returns the corrected playing index so the current track keeps playing
//! while items move around it.

/// Converts a drop slot (an insertion gap `0..=len` between rows) into the final index of
/// the moved item, or `None` when dropping there would not change the order.
pub fn slot_to_target(from: usize, slot: usize, len: usize) -> Option<usize> {
    if from >= len {
        return None;
    }
    let slot = slot.min(len);
    let to = if slot > from { slot - 1 } else { slot };
    (to != from).then_some(to)
}

/// Re-maps the playing index after the item at `from` moved to `to`.
pub fn remap_index_after_move(cur: Option<usize>, from: usize, to: usize) -> Option<usize> {
    cur.map(|c| {
        if c == from {
            to
        } else if from < c && to >= c {
            c - 1
        } else if from > c && to <= c {
            c + 1
        } else {
            c
        }
    })
}

/// Moves `queue[from]` to index `to` (clamped to the end) and returns the new playing index.
pub fn move_item<T>(queue: &mut Vec<T>, cur: Option<usize>, from: usize, to: usize) -> Option<usize> {
    if from >= queue.len() {
        return cur;
    }
    let to = to.min(queue.len() - 1);
    if from == to {
        return cur;
    }
    let item = queue.remove(from);
    queue.insert(to, item);
    remap_index_after_move(cur, from, to)
}

/// Final index that places the queue item at `from` immediately after the current track.
pub fn play_next_target(cur: Option<usize>, from: usize) -> usize {
    match cur {
        Some(c) if from > c => c + 1,
        Some(c) if from < c => c,
        Some(_) => from,
        None => 0,
    }
}

/// Inserts `items` right after the current track (or at the front when nothing is current).
/// The playing index never changes because nothing is inserted before it.
pub fn insert_after_current<T>(queue: &mut Vec<T>, cur: Option<usize>, items: Vec<T>) -> Option<usize> {
    let at = match cur {
        Some(c) if c < queue.len() => c + 1,
        _ => 0,
    };
    queue.splice(at..at, items);
    cur
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slot_to_target_ignores_noop_drops_and_adjusts_downward_moves() {
        assert_eq!(slot_to_target(2, 2, 5), None);
        assert_eq!(slot_to_target(2, 3, 5), None);
        assert_eq!(slot_to_target(2, 0, 5), Some(0));
        assert_eq!(slot_to_target(2, 5, 5), Some(4));
        assert_eq!(slot_to_target(0, 2, 5), Some(1));
        assert_eq!(slot_to_target(0, 99, 5), Some(4));
        assert_eq!(slot_to_target(7, 0, 5), None);
    }

    #[test]
    fn move_item_keeps_current_track_index_correct() {
        // Move the current track itself.
        let mut q = vec!['a', 'b', 'c', 'd'];
        assert_eq!(move_item(&mut q, Some(1), 1, 3), Some(3));
        assert_eq!(q, ['a', 'c', 'd', 'b']);

        // Move an earlier item past the current one.
        let mut q = vec!['a', 'b', 'c', 'd'];
        assert_eq!(move_item(&mut q, Some(2), 0, 3), Some(1));
        assert_eq!(q, ['b', 'c', 'd', 'a']);
        assert_eq!(q[1], 'c');

        // Move a later item before the current one.
        let mut q = vec!['a', 'b', 'c', 'd'];
        assert_eq!(move_item(&mut q, Some(1), 3, 0), Some(2));
        assert_eq!(q, ['d', 'a', 'b', 'c']);
        assert_eq!(q[2], 'b');

        // Moves that do not cross the current track leave it alone.
        let mut q = vec!['a', 'b', 'c', 'd'];
        assert_eq!(move_item(&mut q, Some(0), 3, 2), Some(0));
        assert_eq!(q, ['a', 'b', 'd', 'c']);

        // Out-of-range targets clamp to the end; invalid sources are ignored.
        let mut q = vec!['a', 'b', 'c'];
        assert_eq!(move_item(&mut q, None, 0, usize::MAX), None);
        assert_eq!(q, ['b', 'c', 'a']);
        assert_eq!(move_item(&mut q, Some(1), 9, 0), Some(1));
        assert_eq!(q, ['b', 'c', 'a']);
    }

    #[test]
    fn play_next_target_places_item_right_after_current() {
        for (cur, from) in [(1usize, 3usize), (2, 0), (0, 3), (3, 1)] {
            let mut q = vec!['a', 'b', 'c', 'd'];
            let moved = q[from];
            let playing = q[cur];
            let to = play_next_target(Some(cur), from);
            let new_cur = move_item(&mut q, Some(cur), from, to).unwrap();
            assert_eq!(q[new_cur], playing, "current track must stay current");
            assert_eq!(q[new_cur + 1], moved, "moved track must play next");
        }
        assert_eq!(play_next_target(None, 3), 0);
        assert_eq!(play_next_target(Some(2), 2), 2);
    }

    #[test]
    fn insert_after_current_inserts_without_shifting_current() {
        let mut q = vec![1, 2, 3];
        assert_eq!(insert_after_current(&mut q, Some(0), vec![9, 8]), Some(0));
        assert_eq!(q, [1, 9, 8, 2, 3]);

        let mut q = vec![1, 2, 3];
        assert_eq!(insert_after_current(&mut q, Some(2), vec![9]), Some(2));
        assert_eq!(q, [1, 2, 3, 9]);

        let mut q = vec![1, 2];
        assert_eq!(insert_after_current(&mut q, None, vec![9]), None);
        assert_eq!(q, [9, 1, 2]);

        let mut q: Vec<i32> = Vec::new();
        assert_eq!(insert_after_current(&mut q, None, vec![4]), None);
        assert_eq!(q, [4]);
    }
}
