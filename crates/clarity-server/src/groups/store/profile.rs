//! The name an account shares. The server sends it only next to the
//! account's code, to people who can already see that code. An invitation
//! shows it too, without the code.
use super::*;
use clarity_protocol::{SharedName, profile};

/// Any device of the account may set the name.
pub(super) fn set(db: &Connection, account: &str, input: &str) -> DbResult<()> {
    let name = profile::parse(input).ok_or(GroupError::Invalid)?;
    if name.is_empty() {
        return clear(db, account);
    }
    if !exists(db, "SELECT 1 FROM members WHERE code=?1", [account])? {
        return Err(GroupError::Forbidden.into());
    }
    db.execute(
        "INSERT INTO profiles(account,name) VALUES(?1,?2)
         ON CONFLICT(account) DO UPDATE SET name=excluded.name",
        [account, &name],
    )?;
    Ok(())
}

/// Forget the kept copies too. They can outlive the last membership, so
/// clearing does not need one.
fn clear(db: &Connection, account: &str) -> DbResult<()> {
    for query in [
        "DELETE FROM profiles WHERE account=?1",
        "UPDATE bans SET name=NULL WHERE code=?1",
        "UPDATE blocks SET name=NULL WHERE target=?1",
        "UPDATE direct_archives SET name=NULL WHERE peer=?1",
    ] {
        db.execute(query, [account])?;
    }
    Ok(())
}

/// The account's name now, or empty. The caller decides who may read it.
pub(super) fn current(db: &Connection, account: &str) -> DbResult<String> {
    Ok(db
        .prepare_cached("SELECT name FROM profiles WHERE account=?1")?
        .query_row([account], |r| r.get(0))
        .optional()?
        .unwrap_or_default())
}

/// The name a new block keeps. Any code can be blocked, so only a name that
/// the caller's own snapshot shows may be copied. A live name comes first.
pub(super) fn shown(groups: &[GroupSnapshot], code: &str) -> Option<String> {
    let members = groups.iter().flat_map(|g| &g.members);
    let peers = groups.iter().filter_map(|g| g.direct.as_ref());
    let banned = groups.iter().filter_map(|g| g.ban_names.as_ref()).flatten();
    members
        .filter(|m| m.code == code)
        .filter_map(|m| m.name.as_ref())
        .chain(
            peers
                .filter(|d| d.peer == code)
                .filter_map(|d| d.name.as_ref()),
        )
        .chain(banned.filter(|b| b.code == code).map(|b| &b.name))
        .find(|name| !name.is_empty())
        .cloned()
}

/// Reads rows of a code and the name kept with it.
pub(super) fn kept(
    db: &Connection,
    query: &str,
    args: impl Params,
) -> rusqlite::Result<Vec<SharedName>> {
    rows(db, query, args, |r| {
        Ok(SharedName {
            code: r.get(0)?,
            name: r.get(1)?,
        })
    })
}
