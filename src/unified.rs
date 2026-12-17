//! Merge inboxes by date without copying mail into another database.
//! Each cursor retains at most one page of message summaries.
use crate::{
    Result,
    profiles::Profiles,
    store::{Item, PAGE, Store},
};
use std::collections::{BinaryHeap, VecDeque};

pub struct Row {
    pub profile: i64,
    pub address: String,
    pub item: Item,
}
#[derive(Default)]
pub struct Inbox {
    pub rows: Vec<Row>,
    pub unavailable: Vec<String>,
    pub more: bool,
}
struct Cursor {
    profile: i64,
    address: String,
    db: Store,
    page: i64,
    rows: VecDeque<Item>,
    more: bool,
}
impl Cursor {
    fn fetch(&mut self, query: &str) -> Result<()> {
        if self.rows.is_empty() && self.more {
            let mut rows = self.db.list("inbox", query, self.page)?;
            self.more = rows.len() > PAGE as usize;
            rows.truncate(PAGE as usize);
            self.rows = rows.into();
            self.page += 1;
        }
        Ok(())
    }
}
impl Profiles {
    pub fn unified(&self, query: &str, page: usize) -> Result<Inbox> {
        let mut result = Inbox::default();
        let mut cursors = Vec::new();
        let mut heap = BinaryHeap::new();
        for (profile, address) in self.list()? {
            let Ok((_, db)) = self.open_mailbox(profile) else {
                result.unavailable.push(address);
                continue;
            };
            let mut cursor = Cursor {
                profile,
                address,
                db,
                page: 0,
                rows: VecDeque::new(),
                more: true,
            };
            cursor.fetch(query)?;
            if let Some(first) = cursor.rows.front() {
                heap.push((first.date, first.id, cursors.len()));
                cursors.push(cursor);
            }
        }
        let mut skip = page.saturating_mul(PAGE as usize);
        while let Some((_, _, index)) = heap.pop() {
            if result.rows.len() == PAGE as usize {
                result.more = true;
                break;
            }
            let cursor = &mut cursors[index];
            let item = cursor.rows.pop_front().unwrap();
            if skip > 0 {
                skip -= 1;
            } else {
                result.rows.push(Row {
                    profile: cursor.profile,
                    address: cursor.address.clone(),
                    item,
                });
            }
            cursor.fetch(query)?;
            if let Some(next) = cursor.rows.front() {
                heap.push((next.date, next.id, index));
            }
        }
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transport::Account;
    #[test]
    fn accounts_keep_distinct_ids_and_active_selection() -> Result<()> {
        let dir = std::env::temp_dir().join(format!(
            "unified-{}-{}",
            std::process::id(),
            time::OffsetDateTime::now_utc().unix_timestamp_nanos()
        ));
        std::fs::create_dir(&dir)?;
        let root = dir.join("mail.sqlite3");
        {
            let catalog = Profiles::open(&root)?;
            let (_, a) = catalog.select(0)?;
            let id = catalog.add(&Account {
                email: "b@example.org".into(),
                imap: String::new(),
                smtp: String::new(),
                password: String::new(),
                oauth: false,
            })?;
            let (_, b) = catalog.select(id)?;
            for i in 0..45 {
                for (offset, db) in [(0, &a), (1, &b)] {
                    let n = i * 2 + offset;
                    let message = db.save(
                        format!("Subject: Test {n}\n\nbody").as_bytes(),
                        "inbox",
                        None,
                    )?;
                    db.connection().exec(
                        "UPDATE mail SET stamp=? WHERE id=?",
                        &[
                            crate::sqlite::Value::Int(n),
                            crate::sqlite::Value::Int(message),
                        ],
                    )?;
                }
            }
            let mut found = Vec::new();
            for p in 0..3 {
                let page = catalog.unified("", p)?;
                assert_eq!(page.more, p < 2);
                for r in page.rows {
                    assert_eq!(r.profile, if r.item.date % 2 == 1 { id } else { 0 });
                    found.push(r.item.date);
                }
            }
            assert_eq!(found, (0..90).rev().collect::<Vec<_>>());
            let exact = catalog.unified("Test 89", 0)?;
            assert_eq!(exact.rows.len(), 1);
            let one = &exact.rows[0];
            catalog
                .open_mailbox(one.profile)?
                .1
                .action(one.item.id, "trash")?;
            assert_eq!(catalog.unified("", 0)?.rows[0].item.subject, "Test 88");
            assert_eq!(catalog.active()?, id);
        }
        std::fs::remove_dir_all(&dir)?;
        Ok(())
    }
}
