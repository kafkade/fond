//! Hybrid logical clock (ADR-025 §6.5), persisted in `hlc_state`.

use rusqlite::Connection;

use crate::StoreError;

/// One HLC reading.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Hlc {
    /// Unix milliseconds.
    pub w: u64,
    pub c: u16,
}

/// Advance for a local write: `w' = max(w, now)`; `c' = c + 1` if `w'` equals
/// `w`, else 0. A clock set backwards never moves `w` back. Returns `None` when
/// the counter would overflow; the writer must wait until `now > w`.
pub fn tick(last: Hlc, now_ms: u64) -> Option<Hlc> {
    if now_ms > last.w {
        Some(Hlc { w: now_ms, c: 0 })
    } else {
        Some(Hlc {
            w: last.w,
            c: last.c.checked_add(1)?,
        })
    }
}

/// Advance on receiving a remote write (§6.5): `w' = max(w, now, remote.w)`;
/// the counter follows the standard HLC receive rule. A saturated counter
/// stays at its maximum; the next local write waits for the clock.
pub fn receive(local: Hlc, now_ms: u64, remote: Hlc) -> Hlc {
    let w = local.w.max(now_ms).max(remote.w);
    let c = if w == local.w && w == remote.w {
        local.c.max(remote.c).saturating_add(1)
    } else if w == local.w {
        local.c.saturating_add(1)
    } else if w == remote.w {
        remote.c.saturating_add(1)
    } else {
        0
    };
    Hlc { w, c }
}

pub(crate) fn load(conn: &Connection) -> Result<Hlc, StoreError> {
    let (w, c): (i64, i64) =
        conn.query_row("SELECT w, c FROM hlc_state WHERE id = 1", [], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })?;
    Ok(Hlc {
        w: u64::try_from(w).unwrap_or(0),
        c: u16::try_from(c).unwrap_or(u16::MAX),
    })
}

pub(crate) fn store(conn: &Connection, hlc: Hlc) -> Result<(), StoreError> {
    conn.execute(
        "UPDATE hlc_state SET w = ?1, c = ?2 WHERE id = 1",
        rusqlite::params![hlc.w as i64, i64::from(hlc.c)],
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ticks_follow_the_local_write_rule() {
        let start = Hlc { w: 100, c: 7 };
        assert_eq!(tick(start, 150), Some(Hlc { w: 150, c: 0 }));
        assert_eq!(tick(start, 100), Some(Hlc { w: 100, c: 8 }));
        // A clock set backwards never moves w back.
        assert_eq!(tick(start, 10), Some(Hlc { w: 100, c: 8 }));
        assert_eq!(
            tick(
                Hlc {
                    w: 100,
                    c: u16::MAX
                },
                100
            ),
            None
        );
        assert_eq!(
            tick(
                Hlc {
                    w: 100,
                    c: u16::MAX
                },
                101
            ),
            Some(Hlc { w: 101, c: 0 })
        );
    }
}
