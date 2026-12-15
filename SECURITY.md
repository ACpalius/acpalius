# Security policy · Güvenlik politikası

## English

ACpalius runs a root daemon on servers, so security reports matter a great deal.

**Please do not open a public issue for a vulnerability.** Report it privately with GitHub's *Report a vulnerability* button on the [Security tab](https://github.com/ACpalius/acpalius/security/advisories/new). Include the version, the steps to reproduce, and the impact you see. We will acknowledge the report, work on a fix, and credit you in the release notes if you wish.

Supported versions: the latest release.

Design promises you can test against: the web process is unprivileged; the daemon accepts only typed requests and re-validates them; no shell is used; site users have no shell and SFTP uses keys only; sites cannot reach the panel; secrets are encrypted at rest and never written to logs or pages. A way around any of these is a vulnerability.

## Türkçe

ACpalius sunucularda root bir daemon çalıştırır; bu yüzden güvenlik bildirimleri çok önemlidir.

**Açık için lütfen herkese açık bir sorun (issue) açmayın.** GitHub'ın [Security sekmesindeki](https://github.com/ACpalius/acpalius/security/advisories/new) *Report a vulnerability* düğmesiyle özel olarak bildirin. Sürümü, yeniden üretme adımlarını ve gördüğünüz etkiyi yazın. Bildirimi onaylarız, düzeltme üzerinde çalışırız ve isterseniz sürüm notlarında adınızı anarız.

Desteklenen sürümler: son sürüm.

Sınayabileceğiniz tasarım sözleri: web süreci yetkisizdir; daemon yalnızca tipli istekleri kabul eder ve yeniden doğrular; shell kullanılmaz; site kullanıcılarının shell'i yoktur ve SFTP yalnızca anahtarla çalışır; siteler panele erişemez; gizli değerler diskte şifrelidir ve loglara veya sayfalara yazılmaz. Bunlardan birini aşmanın herhangi bir yolu bir güvenlik açığıdır.
