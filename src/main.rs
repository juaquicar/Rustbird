mod desktop;
use rustbird::{Result, store::Store};
use std::{env, fs, os::unix::fs::DirBuilderExt, path::PathBuf};

fn profile_dir() -> Result<PathBuf> {
    let data = env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| env::var_os("HOME").map(|p| PathBuf::from(p).join(".local/share")))
        .ok_or("Define HOME o XDG_DATA_HOME")?;
    Ok(data.join("rustbird"))
}
fn profile() -> Result<PathBuf> {
    let dir = profile_dir()?;
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&dir)?;
    Ok(dir.join("mail.sqlite3"))
}
fn run() -> Result<()> {
    let mut args = env::args().skip(1).peekable();
    let demo = args.peek().is_some_and(|s| s == "--demo");
    if demo {
        args.next();
    }
    let mut command = args.next();
    let mut initial = None;
    if let Some(uri) = command.as_deref()
        && uri
            .get(..7)
            .is_some_and(|s| s.eq_ignore_ascii_case("mailto:"))
    {
        initial = Some(rustbird::mailto::parse(uri)?);
        command = None;
    }
    if matches!(command.as_deref(), Some("-V" | "--version")) {
        println!("Rustbird {}", env!("CARGO_PKG_VERSION"));
        return Ok(());
    }
    if matches!(command.as_deref(), Some("-h" | "--help")) {
        println!(
            "Rustbird {}\n\nrustbird [--demo]                 Abrir la interfaz de correo\nrustbird mailto:ana@ejemplo.es   Redactar un mensaje sin enviarlo\nrustbird --import ARCHIVO...      Importar EML o mbox\nrustbird --import-tree DIRECTORIO Importar una copia de perfil o Maildir\nrustbird --search CONSULTA        Buscar hasta 40 mensajes\nrustbird --show ID                Mostrar el texto de un mensaje\nrustbird --backup CARPETA         Copiar todos los buzones a una carpeta nueva\nrustbird --verify-backup CARPETA  Verificar las sumas BLAKE3 de la copia\nrustbird --restore-backup CARPETA Restaurar solo en un perfil inexistente\nrustbird --demo --snapshot PNG    Capturar una vista de ejemplo",
            env!("CARGO_PKG_VERSION")
        );
        return Ok(());
    }
    if let Some(op @ ("--backup" | "--verify-backup" | "--restore-backup")) = command.as_deref() {
        let folder = PathBuf::from(args.next().ok_or("Falta la carpeta de la copia")?);
        if demo || args.next().is_some() {
            return Err("Consulta rustbird --help".into());
        }
        let n = match op {
            "--backup" => rustbird::backup::create(&profile_dir()?.join("mail.sqlite3"), &folder)?,
            "--verify-backup" => rustbird::backup::verify(&folder)?,
            _ => {
                let dest = profile_dir()?;
                fs::DirBuilder::new()
                    .mode(0o700)
                    .recursive(true)
                    .create(dest.parent().ok_or("Ruta de datos incorrecta")?)?;
                rustbird::backup::restore(&folder, &dest)?
            }
        };
        println!("Operación completada · {n} buzones");
        return Ok(());
    }
    let path = if demo {
        PathBuf::from(":memory:")
    } else {
        profile()?
    };
    let store = if !demo
        && matches!(
            command.as_deref(),
            Some("--import" | "--import-tree" | "--search" | "--show")
        ) {
        let profiles = rustbird::profiles::Profiles::open(&path)?;
        profiles.select(profiles.active()?)?.1
    } else {
        Store::open(&path)?
    };
    if demo {
        store.import(&include_bytes!("../samples/demo.mbox")[..])?;
    }
    match command.as_deref() {
        Some("--import-tree") => {
            let file = args.next().ok_or("Indica una carpeta de correo")?;
            println!(
                "{}",
                rustbird::migration::import_tree(&store, file.as_ref())?
            );
        }
        Some("--import") => {
            if args.peek().is_none() {
                return Err("Indica un archivo EML o mbox".into());
            }
            for file in args {
                println!("{file} · {}", store.import_file(file.as_ref())?);
            }
        }
        Some("--search") => {
            let query = args.collect::<Vec<_>>().join(" ");
            let rows = store.list("all", &query, 0)?;
            for item in rows.iter().take(40) {
                println!(
                    "{}\t{}\t{}",
                    item.id,
                    clean(&item.sender),
                    clean(&item.subject)
                );
            }
            if rows.len() > 40 {
                println!("Hay más resultados en la aplicación.")
            }
        }
        Some("--show") => {
            let item = store.get(args.next().ok_or("Falta ID")?.parse()?)?;
            println!(
                "{}\n{}\n\n{}",
                clean(&item.sender),
                clean(&item.subject),
                clean(&item.body)
            );
        }
        None | Some("--snapshot") => {
            let screenshot = if command.is_some() {
                Some(args.next().ok_or("Falta el nombre de la captura")?)
            } else {
                None
            };
            if args.next().is_some() {
                return Err("Argumentos de más. Consulta rustbird --help".into());
            }
            if env::var_os("DISPLAY").is_none()
                && env::var_os("WAYLAND_DISPLAY").is_none()
                && env::var_os("QT_QPA_PLATFORM").is_none()
            {
                return Err(
                    "Sin escritorio. Ejecuta rustbird --help para ver los comandos de terminal"
                        .into(),
                );
            }
            desktop::run(store, path, demo, screenshot, initial)?;
        }
        _ => return Err("Comando desconocido. Consulta rustbird --help".into()),
    }
    Ok(())
}
fn clean(s: &str) -> String {
    s.chars()
        .filter(|c| !c.is_control() || *c == '\n')
        .collect()
}
fn main() {
    if let Err(e) = run() {
        eprintln!("Rustbird · {e}");
        std::process::exit(1);
    }
}
