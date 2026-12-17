//! Optional live smoke test. Never authenticate or submit mail.
use super::*;

#[test]
#[ignore = "opens TLS connections to public IMAP and SMTP endpoints"]
fn public_mail_tls() {
    let endpoints = [
        ("imap.gmail.com:993", true),
        ("smtp.gmail.com:465", false),
        ("outlook.office365.com:993", true),
        ("smtp-mail.outlook.com:587", false),
        ("imap.mail.yahoo.com:993", true),
        ("smtp.mail.yahoo.com:465", false),
    ];
    let jobs = endpoints.map(|(host, incoming)| {
        std::thread::spawn(move || {
            let result = check(host, incoming);
            eprintln!("{host} {result:?}");
            result.is_ok()
        })
    });
    assert!(jobs.map(|job| job.join().unwrap()).into_iter().all(|ok| ok));
}

fn check(host: &str, incoming: bool) -> Result<()> {
    let endpoint = if incoming {
        Endpoint::incoming(host)?
    } else {
        Endpoint::smtp(host)?
    };
    let mut roots = RootCertStore::empty();
    roots.add_parsable_certificates(rustls_native_certs::load_native_certs().certs);
    let mut socket = endpoint.connect(roots)?;
    socket.get_mut().write_all(if incoming {
        b"A LOGOUT\r\n"
    } else {
        b"QUIT\r\n"
    })?;
    socket.get_mut().flush()?;
    Ok(())
}
