use rustbird::{
    MAX_MESSAGE,
    migration::import_tree,
    store::{Item, Store},
};
use std::{
    fs::{self, DirBuilder, File},
    io::Write,
    os::unix::{
        fs::{DirBuilderExt, symlink},
        net::UnixListener,
    },
    path::{Path, PathBuf},
    sync::atomic::{AtomicUsize, Ordering},
};

struct Tree(PathBuf);
impl Tree {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let path = std::env::temp_dir().join(format!(
            "rustbird-migration-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        DirBuilder::new().mode(0o700).create(&path).unwrap();
        Self(path)
    }

    fn put(&self, name: &str, data: impl AsRef<[u8]>) {
        let path = self.0.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, data).unwrap();
    }
}

impl Drop for Tree {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

fn db() -> Store {
    Store::open(Path::new(":memory:")).unwrap()
}

fn messages(db: &Store, folder: &str) -> Vec<Item> {
    let (key, _) = db
        .folders()
        .unwrap()
        .into_iter()
        .find(|(_, name)| name == folder)
        .unwrap_or_else(|| panic!("Falta la carpeta {folder}"));
    db.list(&key, "", 0).unwrap()
}

const MAIL: &str = "Subject: Reunión\r\nFrom: ana@example.org\r\n\r\nSolo datos sintéticos\r\n";
const BOX: &str = "From - Tue Dec 15 10:00:00 2026\nSubject: Uno\nX-Mozilla-Status: 0005\n\nInicio\n\
                   From - Tue Dec 15 10:01:00 2026\nSubject: Dos\n\nFin\n\
                   From - Tue Dec 15 10:02:00 2026\nSubject: Eliminado\nX-Mozilla-Status: 0008\n\nx\n";

#[test]
fn profile_import_preserves_nested_local_and_imap_folders() {
    let tree = Tree::new();
    let db = db();
    tree.put("perfil/Mail/Local Folders/Inbox", BOX);
    tree.put(
        "perfil/Mail/Local Folders/Inbox.sbd/Clientes.sbd/2026.mbox",
        BOX,
    );
    tree.put("perfil/Mail/Local Folders/Vacía", "");
    tree.put("perfil/Mail/Local Folders/Vacía.msf", BOX);
    tree.put("perfil/ImapMail/imap.example.org/Proyectos/A.EML", MAIL);
    tree.put("perfil/ImapMail/imap.example.org/Proyectos/B.eml", MAIL);
    tree.put("perfil/ImapMail/imap.example.org/Con.punto", BOX);
    tree.put("perfil/ImapMail/imap.example.org/Con.punto.msf", BOX);
    tree.put("perfil/no-importar.eml", MAIL);
    tree.put("perfil/storage/oculto.eml", MAIL);
    let path = tree.0.join("perfil");
    let r = import_tree(&db, &path).unwrap();
    assert_eq!((r.added, r.duplicates, r.skipped), (7, 1, 3));
    assert_eq!(messages(&db, "Local Folders/Inbox").len(), 2);
    let nested = messages(&db, "Local Folders/Inbox/Clientes/2026");
    assert_eq!(nested.len(), 2);
    assert!(
        nested
            .iter()
            .any(|m| m.subject == "Uno" && m.read && m.starred)
    );
    assert!(messages(&db, "Local Folders/Vacía").is_empty());
    assert_eq!(messages(&db, "imap.example.org/Con.punto").len(), 2);
    let msg = &messages(&db, "imap.example.org/Proyectos")[0];
    assert_eq!(db.raw(msg.id).unwrap(), MAIL.as_bytes());
    assert!(db.list("inbox", "", 0).unwrap().is_empty());
    let again = import_tree(&db, &path).unwrap();
    assert_eq!((again.added, again.duplicates, again.skipped), (0, 8, 3));
    assert_eq!(
        fs::read(path.join("Mail/Local Folders/Inbox")).unwrap(),
        BOX.as_bytes()
    );
}

#[test]
fn maildir_flags_and_nested_folders() {
    let tree = Tree::new();
    let db = db();
    tree.put("Cuenta/cur/1.host:2,FS", MAIL);
    tree.put("Cuenta/cur/2.host:2,T", "Subject: Eliminado\n\nX");
    tree.put("Cuenta/new/3.host", "Subject: Nuevo\n\nY");
    tree.put("Cuenta/new/4.host", MAIL);
    tree.put("Cuenta/tmp/5.host", "Subject: En curso\n\nZ");
    tree.put(
        "Cuenta/.Trabajo.Proyectos/cur/6:2,",
        "Subject: Sin marcas\nX-Mozilla-Status: 0005\n\nX",
    );
    tree.put(
        "Cuenta/Archivo/cur/7",
        "Subject: Thunderbird\nX-Mozilla-Status: 0005\n\nX",
    );
    let r = import_tree(&db, &tree.0.join("Cuenta")).unwrap();
    assert_eq!((r.added, r.duplicates, r.skipped), (4, 1, 1));
    let inbox = messages(&db, "Cuenta");
    assert_eq!(inbox.len(), 2);
    assert!(
        inbox
            .iter()
            .any(|m| m.subject == "Reunión" && m.starred && m.read)
    );
    assert!(
        inbox
            .iter()
            .any(|m| m.subject == "Nuevo" && !m.starred && !m.read)
    );
    let item = &messages(&db, "Cuenta/Trabajo/Proyectos")[0];
    assert!(!item.starred && !item.read);
    let item = &messages(&db, "Cuenta/Archivo")[0];
    assert!(item.starred && item.read);
    let other = self::db();
    assert_eq!(
        import_tree(&other, &tree.0.join("Cuenta/new"))
            .unwrap()
            .added,
        2
    );
    assert_eq!(messages(&other, "Cuenta").len(), 2);
}

#[test]
fn metadata_links_and_non_regular_files_are_never_imported() {
    let tree = Tree::new();
    let db = db();
    tree.put("fuera/secreto.eml", "Subject: Privado\n\nFuera del perfil");
    tree.put("Cuenta/entrada.eml", MAIL);
    for filename in [
        "Inbox.msf",
        "logins.json",
        "key4.db",
        "prefs.js",
        "global-messages-db.sqlite",
        "popstate.dat",
        "passwords",
        "credentials",
        "msgFilterRules.dat",
        "lock",
    ] {
        tree.put(&format!("Cuenta/{filename}"), BOX);
    }
    tree.put("Cuenta/Inbox.mozmsgs/index.eml", MAIL);
    tree.put("Cuenta/.cache/index.eml", MAIL);
    tree.put("Cuenta/cur/logins.json", "Subject: Privado\n\nX");
    let dir = tree.0.join("Cuenta");
    let outside = tree.0.join("fuera");
    symlink(&outside, dir.join("externo")).unwrap();
    symlink(outside.join("secreto.eml"), dir.join("enlace.eml")).unwrap();
    fs::hard_link(outside.join("secreto.eml"), dir.join("duro.eml")).unwrap();
    let _socket = UnixListener::bind(dir.join("canal.eml")).unwrap();
    let r = import_tree(&db, &dir).unwrap();
    assert_eq!((r.added, r.duplicates, r.skipped), (1, 0, 0));
    assert_eq!(db.list("all", "", 0).unwrap().len(), 1);
    assert!(db.list("all", "Privado", 0).unwrap().is_empty());
    assert!(import_tree(&db, &dir.join("externo")).is_err());
    assert!(import_tree(&db, &dir.join("externo/..")).is_err());
    symlink(&outside, tree.0.join("Mail")).unwrap();
    assert!(import_tree(&db, &tree.0).is_err());
}

#[test]
fn empty_and_invalid_sources_have_clear_outcomes() {
    let tree = Tree::new();
    let db = db();
    assert!(import_tree(&db, &tree.0).is_err());
    assert!(import_tree(&db, &tree.0.join("inexistente")).is_err());
    tree.put("mail.eml", "no es correo");
    tree.put("basura.mbox", "sin separadores");
    assert!(import_tree(&db, &tree.0.join("mail.eml")).is_err());
    assert_eq!(import_tree(&db, &tree.0).unwrap().skipped, 2);
    assert!(db.list("all", "", 0).unwrap().is_empty());
}

#[test]
fn failed_mailbox_rolls_back_just_that_file() {
    let tree = Tree::new();
    let db = db();
    tree.put("Local/A.eml", MAIL);
    let mut mbox = File::create(tree.0.join("Local/B.mbox")).unwrap();
    mbox.write_all(BOX.as_bytes()).unwrap();
    mbox.set_len(MAX_MESSAGE as u64 + BOX.len() as u64 + 1)
        .unwrap();
    let err = import_tree(&db, &tree.0.join("Local")).unwrap_err();
    assert!(err.to_string().contains("Local/B"));
    assert_eq!(messages(&db, "Local").len(), 1);
    assert!(messages(&db, "Local/B").is_empty());
    mbox.set_len(BOX.len() as u64).unwrap();
    let r = import_tree(&db, &tree.0.join("Local")).unwrap();
    assert_eq!((r.added, r.duplicates, r.skipped), (2, 1, 1));
}

#[test]
fn direct_mail_directory_adopts_an_explicit_local_folder() {
    let tree = Tree::new();
    let db = db();
    tree.put("Mail/recibo.eml", MAIL);
    tree.put("Mail/cur/1723.host:2,S", "Subject: Cur\n\nX");
    let r = import_tree(&db, &tree.0.join("Mail")).unwrap();
    assert_eq!(r.added, 2);
    assert_eq!(messages(&db, "Mail").len(), 2);
    assert!(db.list("inbox", "", 0).unwrap().is_empty());
}
