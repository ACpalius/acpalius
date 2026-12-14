<?php
// The first page of this site. Replace it with your own files.
declare(strict_types=1);

$turkish = str_starts_with($_SERVER['HTTP_ACCEPT_LANGUAGE'] ?? '', 'tr');
$text = $turkish
    ? ['Site hazır', 'Bu sayfayı görüyorsanız alan adınız, web sunucusu ve PHP birlikte çalışıyor.',
       'Kendi dosyalarınızı Dosya Yöneticisi ya da SFTP ile bu klasöre yükleyin.']
    : ['Your site is ready', 'If you see this page, the domain, the web server and PHP work together.',
       'Upload your own files to this folder with the File Manager or SFTP.'];
?>
<!doctype html>
<html lang="<?= $turkish ? 'tr' : 'en' ?>">
<head>
  <meta charset="utf-8">
  <meta name="viewport" content="width=device-width, initial-scale=1">
  <meta name="robots" content="noindex">
  <title><?= $text[0] ?> · __DOMAIN__</title>
  <style>
    body { margin: 0; min-height: 100vh; display: grid; place-items: center;
           font: 16px/1.6 system-ui, sans-serif; background: #f6f8fb; color: #182433; }
    main { max-width: 32rem; margin: 1rem; padding: 2.5rem; background: #fff;
           border: 1px solid #e6e7e9; border-top: 4px solid #c70e2d; border-radius: 8px; }
    h1 { margin: 0 0 .25rem; font-size: 1.6rem; }
    .domain { margin: 0 0 1.5rem; color: #c70e2d; font-weight: 600; word-break: break-all; }
    .version { margin: 1.5rem 0 0; color: #667382; font-size: .875rem; }
  </style>
</head>
<body>
  <main>
    <h1><?= $text[0] ?></h1>
    <p class="domain">__DOMAIN__</p>
    <p><?= $text[1] ?></p>
    <p><?= $text[2] ?></p>
    <p class="version">PHP <?= PHP_MAJOR_VERSION . '.' . PHP_MINOR_VERSION ?> · ACpalius</p>
  </main>
</body>
</html>
