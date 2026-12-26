//! Owner: lane W6 (inventory list cursor navigation).
//! AI-assisted (Antigravity / Gemini Helium).
//!
//! Clean-room deterministic navigation over inventory panel rows (items, headers, empty cells) corresponding to
//! `src/inventory_navigation.hpp` and `docs/verification/NATIVE_INVENTORY_SORT.md` section 7.
//!
//! **Scope (`ParityMode::Off`):** `ParityMode::Reference` executes the installed game's `MoveDelta` script via the
//! C++ adapter (`src/inventory_navigation.cpp`). Every helper here is **UNVERIFIED in the running game**, uses
//! saturating/Euclidean arithmetic, handles empty / all-header / out-of-range inputs cleanly, and never panics.

use crate::sort::SortedRow;

/// Row classification matching `EEntryKind` semantics for cursor navigation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum EntryKind {
    /// A real selectable inventory item row (`EAK_Source`).
    Source,
    /// A non-selectable category sub-header row.
    Header,
    /// A non-selectable trailing empty cell.
    Empty,
}

/// Result of a navigation move across an entry list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MoveOutcome {
    /// Cursor moved to a new selectable index after visiting `steps` selectable transitions.
    Moved { index: usize, steps: usize },
    /// Cursor stayed on `index` (e.g., `delta == 0`, single selectable item, or clamped at boundary).
    Unchanged { index: usize, steps: usize },
    /// The list contains zero [`EntryKind::Source`] entries.
    NoSelectable,
}

impl MoveOutcome {
    /// The resulting selected index, if any.
    pub fn index(self) -> Option<usize> {
        match self {
            MoveOutcome::Moved { index, .. } | MoveOutcome::Unchanged { index, .. } => Some(index),
            MoveOutcome::NoSelectable => None,
        }
    }
}

/// Projects [`SortedRow`] entries into [`EntryKind`] values for navigation.
pub fn entry_kinds_from_rows(rows: &[SortedRow]) -> Vec<EntryKind> {
    rows.iter()
        .map(|row| match row {
            SortedRow::Header { .. } => EntryKind::Header,
            SortedRow::Item { .. } => EntryKind::Source,
        })
        .collect()
}

/// Returns the first selectable ([`EntryKind::Source`]) index, if any.
pub fn first_source_index(entries: &[EntryKind]) -> Option<usize> {
    entries.iter().position(|&k| k == EntryKind::Source)
}

/// Returns the last selectable ([`EntryKind::Source`]) index, if any.
pub fn last_source_index(entries: &[EntryKind]) -> Option<usize> {
    entries.iter().rposition(|&k| k == EntryKind::Source)
}

/// Resolves `preferred` to a selectable index: returns `preferred` if it is a [`EntryKind::Source`], otherwise the
/// nearest forward selectable row, otherwise the nearest preceding selectable row, or `None` if none exist.
pub fn clamp_to_source(entries: &[EntryKind], preferred: usize) -> Option<usize> {
    if entries.is_empty() {
        return None;
    }
    let start = preferred.min(entries.len().saturating_sub(1));
    if entries[start] == EntryKind::Source {
        return Some(start);
    }
    for (idx, &kind) in entries.iter().enumerate().skip(start.saturating_add(1)) {
        if kind == EntryKind::Source {
            return Some(idx);
        }
    }
    entries
        .iter()
        .enumerate()
        .take(start)
        .rev()
        .find_map(|(idx, &kind)| (kind == EntryKind::Source).then_some(idx))
}

/// Moves the selection by `delta` selectable items starting from `start`, skipping [`EntryKind::Header`] and
/// [`EntryKind::Empty`] rows.
///
/// - When `wrap` is `true`, movement wraps around the selectable items using Euclidean modulo (safe for `i32::MIN`
///   and `i32::MAX`).
/// - When `wrap` is `false`, movement clamps at the first/last selectable item.
/// - If `start` is out of range or sits on a header/empty row, it is first resolved with [`clamp_to_source`].
pub fn move_delta(entries: &[EntryKind], delta: i32, start: usize, wrap: bool) -> MoveOutcome {
    let selectable: Vec<usize> = entries
        .iter()
        .enumerate()
        .filter_map(|(idx, &kind)| (kind == EntryKind::Source).then_some(idx))
        .collect();
    if selectable.is_empty() {
        return MoveOutcome::NoSelectable;
    }
    let Some(resolved_start) = clamp_to_source(entries, start) else {
        return MoveOutcome::NoSelectable;
    };
    let pos = selectable
        .iter()
        .position(|&idx| idx == resolved_start)
        .unwrap_or(0);
    let len = selectable.len();

    let (target_pos, steps) = if delta == 0 || len == 1 {
        (pos, 0usize)
    } else if wrap {
        let len_i = len as i128;
        let next = (pos as i128 + i128::from(delta)).rem_euclid(len_i) as usize;
        let abs_steps = i128::from(delta).unsigned_abs().min(usize::MAX as u128) as usize;
        (next, abs_steps)
    } else if delta > 0 {
        let max_pos = len.saturating_sub(1);
        let moved = (pos as i128 + i128::from(delta)).min(max_pos as i128) as usize;
        (moved, moved.saturating_sub(pos))
    } else {
        let moved = (pos as i128 + i128::from(delta)).max(0) as usize;
        (moved, pos.saturating_sub(moved))
    };

    let target = selectable[target_pos];
    if target == resolved_start {
        MoveOutcome::Unchanged {
            index: target,
            steps,
        }
    } else {
        MoveOutcome::Moved {
            index: target,
            steps,
        }
    }
}

/// Moves the selection across [`SortedRow`] entries directly, skipping [`SortedRow::Header`] rows.
pub fn move_from_rows(rows: &[SortedRow], delta: i32, start: usize, wrap: bool) -> MoveOutcome {
    let kinds = entry_kinds_from_rows(rows);
    move_delta(&kinds, delta, start, wrap)
}

/// Moves the selection by `direction * page_size` selectable entries (saturating multiplication; `page_size == 0`
/// leaves selection unchanged).
pub fn page_delta(
    entries: &[EntryKind],
    start: usize,
    page_size: usize,
    direction: i32,
    wrap: bool,
) -> MoveOutcome {
    if page_size == 0 || direction == 0 {
        return move_delta(entries, 0, start, wrap);
    }
    let step = page_size.min(i32::MAX as usize) as i32;
    let delta = step.saturating_mul(direction.signum());
    move_delta(entries, delta, start, wrap)
}

/// Wraps a sort-configuration index by `delta` (`UNVERIFIED` in game; delegates to
/// [`crate::sort::next_sort_configuration`]).
pub fn wrap_sort_index(current: usize, delta: i32, len: usize) -> usize {
    crate::sort::next_sort_configuration(current, delta, len)
}
