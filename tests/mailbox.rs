use rustbird::store::Store;
use std::path::Path;
fn db() -> Store {
    Store::open(Path::new(":memory:")).unwrap()
}
const DEMO: &[u8] = include_bytes!("../samples/demo.mbox");
#[test]
fn import_search_and_flags() {
    let db = db();
    assert_eq!(db.import(DEMO).unwrap().added, 7);
    assert_eq!(db.import(DEMO).unwrap().duplicates, 7);
    let list = |q| db.list("inbox", q, 0).unwrap();
    assert_eq!(db.unread().unwrap(), 3);
    assert_eq!(list("reunion").len(), 1);
    assert_eq!(list("es:pendiente sin:adjunto").len(), 2);
    assert_eq!(list("asunto:foto de:pablo es:destacado").len(), 1);
    let id = list("de:clara con:adjunto acantilado")[0].id;
    let m = db.get(id).unwrap();
    assert_eq!(m.files[0].name, "Itinerario.txt");
    assert_eq!(m.message_id, "ruta@example.org");
    assert_eq!(list("asunto:foto ' OR 1=1 --").len(), 0);
    db.action(id, "read").unwrap();
    assert_eq!(db.unread().unwrap(), 2);
    db.action(id, "star").unwrap();
    db.action(id, "archive").unwrap();
    assert!(list("de:clara").is_empty());
    assert_eq!(db.list("starred", "", 0).unwrap().len(), 3);
    db.action(id, "trash").unwrap();
    assert_eq!(db.list("starred", "", 0).unwrap().len(), 2);
    db.action(id, "restore").unwrap();
    assert_eq!(db.list("archive", "", 0).unwrap()[0].id, id);
}
#[test]
fn drafts_replace_atomically() {
    let db = db();
    let a = b"Subject: original\n\nx";
    let b = b"Subject: nuevo\n\ny";
    let id = db.save(a, "drafts", None).unwrap();
    db.save(b, "inbox", None).unwrap();
    assert!(db.save(b, "drafts", Some(id)).is_err());
    assert_eq!(db.raw(id).unwrap(), a);
    db.save(b"Subject: distinto\n\nz", "drafts", Some(id))
        .unwrap();
    assert!(db.list("all", "original", 0).unwrap().is_empty());
    assert!(db.get(id).is_err());
}
#[test]
fn mbox_unescape_and_skip_expunged() {
    let db = db();
    let r=db.import(&b"From - Tue Dec 15 10:00:00 2026\nSubject: a\n\n>From Alice\nFrom - Tue Dec 15 11:00:00 2026\nSubject: b\nX-Mozilla-Status: 0008\n\nbody"[..]).unwrap();
    assert_eq!((r.added, r.skipped), (1, 1));
    assert_eq!(db.get(1).unwrap().body.trim(), "From Alice");
}
#[test]
fn eml_preserves_bytes() {
    let db = db();
    let input=&b"Subject: =?utf-8?Q?Caf=C3=A9?=\r\nContent-Type: text/plain; charset=iso-8859-1\r\nContent-Transfer-Encoding: quoted-printable\r\n\r\nOl=E9\r\nFrom Alice\r\n"[..];
    db.import(input).unwrap();
    assert_eq!(db.raw(1).unwrap(), input);
    assert_eq!(db.get(1).unwrap().subject, "Café");
    assert!(db.get(1).unwrap().body.starts_with("Olé"));
}
