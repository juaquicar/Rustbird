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

#[test]
fn preview_reads_indexed_body_and_attachment_metadata() {
    let db = db();
    db.import(DEMO).unwrap();
    let item = &db.list("inbox", "con:adjunto", 0).unwrap()[0];
    let (body, files) = db.preview(item).unwrap();
    assert_eq!(body, db.get(item.id).unwrap().body);
    assert_eq!(files, ["Itinerario.txt  ·  88 bytes"]);
}

#[test]
fn pagination_is_stable_when_dates_match() {
    let db = db();
    let mut mbox = String::new();
    for i in 0..82 {
        mbox.push_str(&format!(
            "From - Tue Dec 15 10:00:00 2026\nSubject: page {i}\n\nmail {i}\n"
        ));
    }
    assert_eq!(db.import(mbox.as_bytes()).unwrap().added, 82);
    let mut ids = Vec::new();
    for p in 0..3 {
        ids.extend(
            db.list("inbox", "page", p)
                .unwrap()
                .into_iter()
                .take(40)
                .map(|i| i.id),
        );
    }
    assert_eq!(ids, (1..=82).rev().collect::<Vec<_>>());
}

#[test]
fn interrupted_file_import_leaves_no_partial_messages() {
    use std::io::{self, BufReader, Read};
    struct Broken;
    impl Read for Broken {
        fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
            Err(io::Error::other("I/O"))
        }
    }
    let db = db();
    assert!(db.import(BufReader::new(DEMO.chain(Broken))).is_err());
    assert!(db.list("inbox", "", 0).unwrap().is_empty());
}
#[test]
fn draft_without_an_account_is_editable() {
    use rustbird::mail::{Mail, compose};
    let db = db();
    let draft = Mail {
        body: "borrador sin cuenta".into(),
        ..Mail::default()
    };
    let raw = compose(&draft).unwrap();
    let id = db.save(&raw, "drafts", None).unwrap();
    assert_eq!(db.get(id).unwrap().body, draft.body);
    assert!(db.get(id).unwrap().to.is_empty());
}

#[test]
fn search_phrases_negation_and_alternatives() {
    let db = db();
    db.import(DEMO).unwrap();
    let count = |q| db.list("inbox", q, 0).unwrap().len();
    assert_eq!(count("de:clara | de:ines"), 2);
    assert_eq!(count("de:clara | de:ines -texto:estación"), 1);
    assert_eq!(count("-de:clara -es:destacado"), 4);
    assert_eq!(count("asunto:\"costa norte\""), 1);
    assert_eq!(count("\"norte costa\""), 0);
    assert_eq!(count("con:adjunto -asunto:costa"), 0);
    assert_eq!(count("texto:\"libro que elegimos\""), 1);
}

#[test]
fn folders_preserve_flags_and_bulk_moves_are_atomic() {
    let db = db();
    let a = db.ensure_folder("Personal/Notas").unwrap();
    let b = db.ensure_folder("Pruebas").unwrap();
    assert_eq!(db.ensure_folder("Personal/Notas").unwrap(), a);
    assert!(db.ensure_folder("../datos").is_err());
    let raw = b"Subject: Dos buzones\n\nMensaje";
    db.receive(raw, true, false).unwrap();
    assert!(db.receive_into(raw, false, true, &a).unwrap());
    assert!(!db.receive_into(raw, false, true, &a).unwrap());
    let row = &db.list(&a, "", 0).unwrap()[0];
    assert!(row.starred && !row.read);
    assert!(db.move_messages(&[row.id, 9999], &b).is_err());
    assert!(db.list(&b, "", 0).unwrap().is_empty());
    db.move_messages(&[row.id], &b).unwrap();
    db.bulk(&[row.id], "read").unwrap();
    assert!(db.list(&b, "", 0).unwrap()[0].read);
    assert_eq!(db.list("all", "", 0).unwrap().len(), 2);
}

#[test]
fn threads_cross_folders_handle_missing_parents_and_cycles() {
    let db = db();
    let add = |mid: &str, parent: &str, folder: &str| {
        db.save(
            format!("Subject: Re: Same\nMessage-ID: <{mid}>\nIn-Reply-To: <{parent}>\n\n{mid}")
                .as_bytes(),
            folder,
            None,
        )
        .unwrap()
    };
    let first = add("child1@x", "missing@x", "inbox");
    add("child2@x", "missing@x", "sent");
    add("reply@x", "child2@x", "archive");
    add("stranger@x", "", "inbox");
    let thread = format!("thread-{first}");
    assert_eq!(db.list(&thread, "", 0).unwrap().len(), 3);
    add("missing@x", "reply@x", "inbox");
    assert_eq!(db.list(&thread, "", 0).unwrap().len(), 4);
    db.action(first, "trash").unwrap();
    assert_eq!(db.list(&thread, "", 0).unwrap().len(), 3);
    let id = db.save(b"Subject: Same\n\nmail", "inbox", None).unwrap();
    assert_eq!(db.list(&format!("thread-{id}"), "", 0).unwrap().len(), 1);
}

#[test]
fn tags_filter_combine_and_rollback_on_error() {
    let db = db();
    db.import(DEMO).unwrap();
    db.set_tag(&[1, 2], 1, true).unwrap();
    db.set_tag(&[1], 3, true).unwrap();
    assert!(db.set_tag(&[1, 9999], 1, false).is_err());
    assert_eq!(db.list("all", "etiqueta:trabajo", 0).unwrap().len(), 2);
    assert_eq!(
        db.list("all", "etiqueta:trabajo -etiqueta:\"por hacer\"", 0)
            .unwrap()[0]
            .id,
        2
    );
    db.set_tag(&[1], 1, false).unwrap();
    assert_eq!(db.list("all", "tag:\"por hacer\"", 0).unwrap()[0].tags, 8);
    assert!(db.set_tag(&[2], 5, true).is_err());
    assert_eq!(db.list("all", "con:etiqueta", 0).unwrap().len(), 2);
    assert_eq!(db.list("all", "sin:etiqueta", 0).unwrap().len(), 5);
    assert_eq!(db.list("all", "-sin:etiqueta", 0).unwrap().len(), 2);
}
