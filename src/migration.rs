//! Importación local de copias de buzones en Ubuntu.
//!
//! Solo procesa el directorio elegido. En un perfil se limita a Mail e ImapMail.
//! Admite mbox con separadores "From ", .eml y mensajes de cur/new. Conserva los
//! nombres en disco, sin consultar índices, credenciales ni servidores. En Maildir
//! reconoce S (leído), F (destacado) y T (eliminado). No importa tmp, etiquetas,
//! filtros ni mensajes que el cliente de origen no haya descargado.
//!
//! Cada archivo se importa en una transacción. Si uno falla, se puede reanudar
//! sin duplicar mensajes idénticos dentro de la misma carpeta. Si el mismo mensaje
//! aparece en dos carpetas, cada una conserva su propia copia.
use crate::{
    Result,
    store::{Report, Store},
};
use std::{
    collections::HashMap,
    fs::{self, File, OpenOptions},
    io::{self, BufRead, BufReader},
    os::{
        fd::AsRawFd,
        unix::fs::{MetadataExt, OpenOptionsExt},
    },
    path::{Path, PathBuf},
};

// Pin each entry before checking its type. O_PATH does not open a device, block
// on a FIFO or read file contents. Reopen only the pinned regular file, even
// if another process replaces the original name while we walk the tree.
fn pin(path: &Path) -> io::Result<File> {
    OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_PATH | libc::O_NOFOLLOW)
        .open(path)
}

fn pinned(file: &File) -> PathBuf {
    PathBuf::from(format!("/proc/self/fd/{}", file.as_raw_fd()))
}

fn selected(root: &Path) -> Result<File> {
    if root.as_os_str().is_empty() {
        return Err("Selecciona una carpeta de correo".into());
    }
    let mut dir = pin(Path::new("."))?;
    for component in root.components() {
        dir = pin(&pinned(&dir).join(component.as_os_str()))?;
        if !dir.metadata()?.is_dir() {
            return Err("Elige una carpeta real, sin enlaces simbólicos".into());
        }
    }
    Ok(dir)
}

fn child_dir(dir: &File, name: &str) -> io::Result<Option<File>> {
    match pin(&pinned(dir).join(name)) {
        Ok(child) if child.metadata()?.is_dir() => Ok(Some(child)),
        Ok(_) => Ok(None),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

fn metadata(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    let base = lower.split_once(":2,").map_or(lower.as_str(), |(v, _)| v);
    let ext = base.rsplit_once('.').map_or("", |(_, ext)| ext);
    base.starts_with('.')
        || base.starts_with("dovecot")
        || base.starts_with("courierimap")
        || matches!(
            base,
            "subscriptions"
                | "maildirfolder"
                | "password"
                | "passwords"
                | "passwd"
                | "id_rsa"
                | "id_ed25519"
                | "auth"
                | "secret"
                | "token"
                | "private_key"
                | "credentials"
                | "logins"
                | "secrets"
                | "tokens"
                | "lock"
                | "foldertree"
        )
        || matches!(
            ext,
            "msf"
                | "mozmsgs"
                | "wdseml"
                | "dat"
                | "db"
                | "dbx"
                | "sqlite"
                | "sqlite3"
                | "sqlite-wal"
                | "sqlite-shm"
                | "ini"
                | "json"
                | "jsonlz4"
                | "js"
                | "xml"
                | "html"
                | "css"
                | "log"
                | "csv"
                | "txt"
                | "ics"
                | "vcf"
                | "ldif"
                | "pem"
                | "key"
                | "p12"
                | "cert"
                | "bak"
                | "tmp"
                | "part"
        )
}

fn has_mail_header(bytes: &[u8]) -> bool {
    bytes
        .split(|&b| b == b'\n')
        .take_while(|line| !line.trim_ascii().is_empty())
        .filter_map(|line| line.iter().position(|&b| b == b':').map(|end| &line[..end]))
        .any(|key| {
            [
                "From",
                "To",
                "Subject",
                "Date",
                "Message-ID",
                "Return-Path",
                "Received",
                "Content-Type",
                "MIME-Version",
                "X-Mozilla-Status",
            ]
            .iter()
            .any(|field| key.eq_ignore_ascii_case(field.as_bytes()))
        })
}

fn join(parent: &str, name: &str) -> String {
    if parent.is_empty() {
        name.into()
    } else {
        format!("{parent}/{name}")
    }
}

fn folder_name(name: &str) -> &str {
    name.strip_suffix(".sbd").unwrap_or(name)
}

struct Importer<'a> {
    db: &'a Store,
    folders: HashMap<String, String>,
    report: Report,
}

impl Importer<'_> {
    fn folder(&mut self, name: &str) -> Result<&str> {
        if !self.folders.contains_key(name) {
            self.folders
                .insert(name.into(), self.db.ensure_folder(name)?);
        }
        Ok(&self.folders[name])
    }

    fn import_file(&mut self, path: &Path, name: &str, parent: &str, maildir: bool) -> Result<()> {
        if metadata(name) {
            return Ok(());
        }
        let lower = name.to_ascii_lowercase();
        let eml = lower.ends_with(".eml");
        let mbox = lower.ends_with(".mbox") || lower.ends_with(".mbx");
        let has_index = || {
            path.with_file_name(format!("{name}.msf"))
                .symlink_metadata()
                .is_ok_and(|m| m.is_file())
        };
        if !maildir && !eml && !mbox && name.contains('.') && !has_index() {
            return Ok(());
        }
        let source = pin(path)?;
        let info = source.metadata()?;
        if !info.is_file() || info.nlink() != 1 {
            return Ok(());
        }
        let flags = if maildir {
            name.rsplit_once(":2,").map(|(_, flags)| flags)
        } else {
            None
        };
        if flags.is_some_and(|f| f.contains('T')) {
            self.report.skipped += 1;
            return Ok(());
        }
        let mut reader = BufReader::new(File::open(pinned(&source))?);
        let prefix = reader.fill_buf()?;
        let target = if maildir || eml {
            if !has_mail_header(prefix) {
                self.report.skipped += 1;
                return Ok(());
            }
            parent.to_owned()
        } else {
            let folder = if mbox {
                Path::new(name)
                    .file_stem()
                    .and_then(|v| v.to_str())
                    .unwrap_or(name)
            } else {
                name
            };
            let target = join(parent, folder);
            if prefix.is_empty() && (mbox || has_index()) {
                self.folder(&target)?;
                return Ok(());
            }
            let first = prefix.split(|&b| b == b'\n').next().unwrap_or_default();
            if !first.starts_with(b"From ")
                || !(first.starts_with(b"From - ")
                    || (first.contains(&b':') && first.split(|&b| b == b' ').count() >= 6))
            {
                if mbox || has_index() {
                    self.report.skipped += 1;
                }
                return Ok(());
            }
            target
        };
        let flags = flags.map(|v| (v.contains('S'), v.contains('F')));
        let db = self.db;
        let key = self.folder(&target)?;
        let report = db
            .import_into(reader, key, flags)
            .map_err(|e| format!("No se pudo importar «{target}» ({e})"))?;
        self.report.added += report.added;
        self.report.duplicates += report.duplicates;
        self.report.skipped += report.skipped;
        Ok(())
    }

    fn maildir(&mut self, dir: &File, parent: &str) -> Result<()> {
        self.folder(parent)?;
        // A Maildir can have millions of individual files. Keep no file list.
        for entry in fs::read_dir(pinned(dir))? {
            let entry = entry?;
            if entry.file_type()?.is_file() {
                self.import_file(
                    &entry.path(),
                    &entry.file_name().to_string_lossy(),
                    parent,
                    true,
                )?;
            }
        }
        Ok(())
    }

    fn walk(&mut self, dir: &File, parent: &str, depth: usize) -> Result<()> {
        if depth > 128 {
            return Err("La jerarquía supera los 128 niveles".into());
        }
        // Mail and ImapMail normally contain account subdirectories. A user
        // may also explicitly select a Maildir named Mail, or export EML files
        // directly into it. Those files need a non-empty local folder name.
        let fallback;
        let direct = if parent.is_empty() {
            fallback = fs::read_link(pinned(dir))?;
            fallback
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("Mail")
        } else {
            parent
        };
        let cur = child_dir(dir, "cur")?;
        let new = child_dir(dir, "new")?;
        let maildir = cur.is_some() || new.is_some();
        for messages in [cur, new].into_iter().flatten() {
            self.maildir(&messages, direct)?;
        }
        let mut entries = fs::read_dir(pinned(dir))?.collect::<io::Result<Vec<_>>>()?;
        entries.sort_by_key(|e| e.file_name());
        for entry in entries {
            let file_type = entry.file_type()?;
            let name = entry.file_name().to_string_lossy().into_owned();
            if file_type.is_file() {
                self.import_file(&entry.path(), &name, direct, false)?;
            } else if file_type.is_dir() {
                if matches!(name.as_str(), "cur" | "new" | "tmp") || name.ends_with(".mozmsgs") {
                    continue;
                }
                let child = pin(&entry.path())?;
                if !child.metadata()?.is_dir() {
                    continue;
                }
                let name = if let Some(sub) = name.strip_prefix('.') {
                    if !maildir
                        || (child_dir(&child, "cur")?.is_none()
                            && child_dir(&child, "new")?.is_none())
                    {
                        continue;
                    }
                    sub.replace('.', "/")
                } else {
                    folder_name(&name).to_owned()
                };
                self.walk(&child, &join(parent, &name), depth + 1)?;
            }
        }
        Ok(())
    }

    fn start(&mut self, dir: &File) -> Result<()> {
        let path = fs::read_link(pinned(dir))?;
        let name = path
            .file_name()
            .ok_or("Elige una carpeta de correo")?
            .to_string_lossy();
        let stores = [child_dir(dir, "Mail")?, child_dir(dir, "ImapMail")?];
        // A linked Mail directory does not enable scanning the rest of a profile.
        if stores.iter().any(Option::is_some)
            || ["Mail", "ImapMail"]
                .iter()
                .any(|name| pinned(dir).join(name).is_symlink())
        {
            for store in stores.into_iter().flatten() {
                self.walk(&store, "", 0)?;
            }
        } else if matches!(name.as_ref(), "Mail" | "ImapMail") {
            self.walk(dir, "", 0)?;
        } else if matches!(name.as_ref(), "cur" | "new") {
            let account = path
                .parent()
                .and_then(Path::file_name)
                .ok_or("Elige la carpeta de la cuenta")?
                .to_string_lossy();
            self.maildir(dir, &account)?;
        } else {
            self.walk(dir, folder_name(&name), 0)?;
        }
        Ok(())
    }
}

/// Import a user-selected profile, account directory, Maildir or folder tree.
/// Requires Linux procfs. Symlinks, multiply-linked files and special files are
/// skipped. The walk supports 128 nested directories. Individual messages
/// must fit the normal 32 MiB import limit. Files with dots in their names
/// require a recognized mailbox extension or a sibling .msf index.
pub fn import_tree(db: &Store, root: &Path) -> Result<Report> {
    let dir = selected(root)?;
    let mut importer = Importer {
        db,
        folders: HashMap::new(),
        report: Report::default(),
    };
    if let Err(e) = importer.start(&dir) {
        return Err(format!("{e}. Se conserva lo ya importado ({})", importer.report).into());
    }
    if importer.folders.is_empty() && importer.report.skipped == 0 {
        return Err("No se encontraron buzones, mensajes EML ni carpetas Maildir".into());
    }
    Ok(importer.report)
}
