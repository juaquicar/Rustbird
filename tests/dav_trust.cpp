// Separate archive member referenced only from the isolated Rust test binary.
// Qt 5 doesn't consistently honor OpenSSL's SSL_CERT_FILE on Ubuntu.
#include <QSslCertificate>
#include <QSslConfiguration>

extern "C" bool rustbird_test_dav_trust(const char *file) {
    const auto certs = QSslCertificate::fromPath(QString::fromUtf8(file));
    if (certs.size() != 1)
        return false;
    auto config = QSslConfiguration::defaultConfiguration();
    config.setCaCertificates(certs);
    QSslConfiguration::setDefaultConfiguration(config);
    return true;
}
