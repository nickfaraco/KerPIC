//! Keep / reject / pick / rating, with undo and redo (ARCHITECTURE.md §6).
//!
//! Every user action is one **batch**: all its changes are logged in `decision_log` with
//! old and new values, so undo and redo replay a whole action at once. A new action
//! discards the redo history, as in any editor.

use rusqlite::{Connection, OptionalExtension, Transaction, params};

use crate::model::{AssetId, Decision, DecisionState};
use crate::store::now_ms;
use crate::{Error, Result};

/// A change to one asset's decision. `None` fields are left as they are.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Change {
    pub asset: AssetId,
    pub state: Option<DecisionState>,
    pub picked: Option<bool>,
    /// `Some(None)` clears the rating.
    pub rating: Option<Option<u8>>,
}

/// A batch that was applied, undone or redone, with the resulting decisions.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct Batch {
    pub id: i64,
    pub decisions: Vec<(AssetId, Decision)>,
}

/// Apply `changes` as one undoable batch. Changes that change nothing are dropped;
/// `None` if nothing changed at all.
pub fn change(conn: &mut Connection, changes: &[Change]) -> Result<Option<Batch>> {
    let tx = conn.transaction()?;
    // A new action makes the undone batches unreachable.
    tx.execute("DELETE FROM decision_log WHERE undone = 1", [])?;
    let id: i64 = tx.query_row(
        "SELECT COALESCE(MAX(batch_id), 0) + 1 FROM decision_log",
        [],
        |r| r.get(0),
    )?;

    let mut decisions = Vec::new();
    for c in changes {
        if let Some(Some(r)) = c.rating
            && !(1..=5).contains(&r)
        {
            return Err(Error::Invalid(format!("rating must be 1–5, got {r}")));
        }
        let old = get_in(&tx, c.asset)?;
        let new = Decision {
            state: c.state.unwrap_or(old.state),
            picked: c.picked.unwrap_or(old.picked),
            rating: c.rating.unwrap_or(old.rating),
        };
        if new == old {
            continue;
        }
        write(&tx, c.asset, &new)?;
        tx.execute(
            "INSERT INTO decision_log (batch_id, asset_id, old_state, new_state, old_picked, new_picked,
                                       old_rating, new_rating, at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![
                id,
                c.asset.0,
                old.state.as_str(),
                new.state.as_str(),
                old.picked,
                new.picked,
                old.rating,
                new.rating,
                now_ms()
            ],
        )?;
        decisions.push((c.asset, new));
    }
    tx.commit()?;
    Ok((!decisions.is_empty()).then_some(Batch { id, decisions }))
}

/// Undo the most recent batch that is not undone yet.
pub fn undo(conn: &mut Connection) -> Result<Option<Batch>> {
    replay(conn, Direction::Undo)
}

/// Redo the most recently undone batch.
pub fn redo(conn: &mut Connection) -> Result<Option<Batch>> {
    replay(conn, Direction::Redo)
}

#[derive(Clone, Copy)]
enum Direction {
    Undo,
    Redo,
}

fn replay(conn: &mut Connection, direction: Direction) -> Result<Option<Batch>> {
    let tx = conn.transaction()?;
    let pick = match direction {
        // Undo the newest done batch; redo the oldest undone one (the next in line).
        Direction::Undo => "SELECT MAX(batch_id) FROM decision_log WHERE undone = 0",
        Direction::Redo => "SELECT MIN(batch_id) FROM decision_log WHERE undone = 1",
    };
    let Some(id): Option<i64> = tx.query_row(pick, [], |r| r.get(0))? else {
        return Ok(None);
    };

    let rows: Vec<(i64, String, bool, Option<u8>)> = {
        let columns = match direction {
            Direction::Undo => "asset_id, old_state, old_picked, old_rating",
            Direction::Redo => "asset_id, new_state, new_picked, new_rating",
        };
        let order = match direction {
            Direction::Undo => "DESC",
            Direction::Redo => "ASC",
        };
        let mut stmt = tx.prepare(&format!(
            "SELECT {columns} FROM decision_log WHERE batch_id = ?1 ORDER BY id {order}"
        ))?;
        stmt.query_map([id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?
            .collect::<rusqlite::Result<_>>()?
    };
    let mut decisions = Vec::with_capacity(rows.len());
    for (asset, state, picked, rating) in rows {
        let decision = Decision {
            state: state.parse()?,
            picked,
            rating,
        };
        write(&tx, AssetId(asset), &decision)?;
        decisions.push((AssetId(asset), decision));
    }
    let undone = matches!(direction, Direction::Undo);
    tx.execute(
        "UPDATE decision_log SET undone = ?2 WHERE batch_id = ?1",
        params![id, undone],
    )?;
    tx.commit()?;
    Ok(Some(Batch { id, decisions }))
}

/// "This one is the best of its group": keep + pick `asset`, reject the other members.
pub fn pick(conn: &mut Connection, group: i64, asset: AssetId) -> Result<Batch> {
    let members: Vec<AssetId> = {
        let mut stmt =
            conn.prepare("SELECT asset_id FROM group_members WHERE group_id = ?1 ORDER BY rank")?;
        stmt.query_map([group], |r| Ok(AssetId(r.get(0)?)))?
            .collect::<rusqlite::Result<_>>()?
    };
    if members.is_empty() {
        return Err(Error::NotFound(format!("group {group}")));
    }
    if !members.contains(&asset) {
        return Err(Error::Invalid(format!(
            "asset {} is not in group {group}",
            asset.0
        )));
    }
    let changes: Vec<Change> = members
        .iter()
        .map(|&m| {
            let chosen = m == asset;
            Change {
                asset: m,
                state: Some(if chosen {
                    DecisionState::Keep
                } else {
                    DecisionState::Reject
                }),
                picked: Some(chosen),
                rating: None,
            }
        })
        .collect();
    // Picking what is already picked changes nothing; report the current state then.
    match change(conn, &changes)? {
        Some(batch) => Ok(batch),
        None => Ok(Batch {
            id: 0,
            decisions: members
                .iter()
                .map(|&m| Ok((m, get(conn, m)?)))
                .collect::<Result<_>>()?,
        }),
    }
}

/// Current decision of an asset.
pub fn get(conn: &Connection, asset: AssetId) -> Result<Decision> {
    get_in(conn, asset)
}

fn get_in(conn: &Connection, asset: AssetId) -> Result<Decision> {
    let row: Option<(String, bool, Option<u8>)> = conn
        .query_row(
            "SELECT state, picked, rating FROM decisions WHERE asset_id = ?1",
            [asset.0],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?;
    let (state, picked, rating) =
        row.ok_or_else(|| Error::NotFound(format!("asset {}", asset.0)))?;
    Ok(Decision {
        state: state.parse()?,
        picked,
        rating,
    })
}

fn write(tx: &Transaction<'_>, asset: AssetId, d: &Decision) -> Result<()> {
    tx.execute(
        "UPDATE decisions SET state = ?2, picked = ?3, rating = ?4, updated_at = ?5 WHERE asset_id = ?1",
        params![asset.0, d.state.as_str(), d.picked, d.rating, now_ms()],
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db;
    use crate::model::GroupKind;
    use crate::store;

    fn setup(n: usize) -> (Connection, Vec<AssetId>) {
        let conn = db::open_in_memory().unwrap();
        let ids = (0..n)
            .map(|_| store::insert_asset(&conn).unwrap())
            .collect();
        (conn, ids)
    }

    fn state(conn: &Connection, a: AssetId) -> DecisionState {
        get(conn, a).unwrap().state
    }

    fn keep(asset: AssetId) -> Change {
        Change {
            asset,
            state: Some(DecisionState::Keep),
            ..Change::default()
        }
    }

    fn reject(asset: AssetId) -> Change {
        Change {
            asset,
            state: Some(DecisionState::Reject),
            ..Change::default()
        }
    }

    #[test]
    fn batches_undo_and_redo_as_a_unit() {
        use DecisionState::*;
        let (mut conn, a) = setup(3);
        change(&mut conn, &[keep(a[0])]).unwrap();
        let b = change(&mut conn, &[reject(a[1]), reject(a[2])])
            .unwrap()
            .unwrap();
        assert_eq!(b.decisions.len(), 2);

        let undone = undo(&mut conn).unwrap().unwrap();
        assert_eq!(undone.id, b.id);
        assert_eq!(
            (state(&conn, a[0]), state(&conn, a[1]), state(&conn, a[2])),
            (Keep, Undecided, Undecided)
        );

        undo(&mut conn).unwrap();
        assert_eq!(state(&conn, a[0]), Undecided);
        assert!(undo(&mut conn).unwrap().is_none(), "nothing left to undo");

        redo(&mut conn).unwrap();
        assert_eq!(
            state(&conn, a[0]),
            Keep,
            "redo replays the oldest undone batch first"
        );
        redo(&mut conn).unwrap();
        assert_eq!((state(&conn, a[1]), state(&conn, a[2])), (Reject, Reject));
        assert!(redo(&mut conn).unwrap().is_none());
    }

    #[test]
    fn a_new_change_clears_the_redo_history() {
        let (mut conn, a) = setup(2);
        change(&mut conn, &[keep(a[0])]).unwrap();
        undo(&mut conn).unwrap();
        change(&mut conn, &[reject(a[1])]).unwrap();
        assert!(redo(&mut conn).unwrap().is_none());
        assert_eq!(state(&conn, a[0]), DecisionState::Undecided);
    }

    #[test]
    fn no_op_changes_are_not_logged_and_ratings_are_checked() {
        let (mut conn, a) = setup(1);
        assert!(
            change(
                &mut conn,
                &[Change {
                    asset: a[0],
                    state: Some(DecisionState::Undecided),
                    ..Change::default()
                }]
            )
            .unwrap()
            .is_none()
        );
        let rated = Change {
            asset: a[0],
            rating: Some(Some(4)),
            ..Change::default()
        };
        change(&mut conn, &[rated]).unwrap().unwrap();
        assert_eq!(get(&conn, a[0]).unwrap().rating, Some(4));
        let bad = Change {
            asset: a[0],
            rating: Some(Some(9)),
            ..Change::default()
        };
        assert!(matches!(change(&mut conn, &[bad]), Err(Error::Invalid(_))));
        let unknown = keep(AssetId(999));
        assert!(matches!(
            change(&mut conn, &[unknown]),
            Err(Error::NotFound(_))
        ));
    }

    #[test]
    fn pick_keeps_one_and_rejects_the_rest_in_one_batch() {
        use DecisionState::*;
        let (mut conn, a) = setup(3);
        store::replace_groups(&conn, &[GroupKind::Burst], &[(GroupKind::Burst, a.clone())])
            .unwrap();
        let group: i64 = conn
            .query_row("SELECT id FROM groups", [], |r| r.get(0))
            .unwrap();

        let batch = pick(&mut conn, group, a[1]).unwrap();
        assert_eq!(batch.decisions.len(), 3);
        assert_eq!(
            (state(&conn, a[0]), state(&conn, a[1]), state(&conn, a[2])),
            (Reject, Keep, Reject)
        );
        assert!(get(&conn, a[1]).unwrap().picked);

        undo(&mut conn).unwrap();
        assert_eq!(state(&conn, a[1]), Undecided);
        assert!(!get(&conn, a[1]).unwrap().picked);

        assert!(matches!(
            pick(&mut conn, group, AssetId(999)),
            Err(Error::Invalid(_))
        ));
        assert!(matches!(pick(&mut conn, 42, a[0]), Err(Error::NotFound(_))));
    }
}
