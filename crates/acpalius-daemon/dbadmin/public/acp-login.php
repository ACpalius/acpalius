<?php
declare(strict_types=1);

// ACpalius database manager: the one-time sign-in the panel hands over.
//
// The panel asks the daemon to open a database. The daemon makes a login
// that only reaches that database and leaves it here in a file named by a
// random token. This page uses the file once, then signs the browser in
// through the program's own login form, so nobody types a password.

const ACP_TOOL = '__TOOL__';
const ACP_RUN = '/run/acpalius-dbadmin';

function acp_fail(): never
{
    http_response_code(403);
    header('Content-Type: text/plain; charset=utf-8');
    header('Cache-Control: no-store');
    exit("This sign-in link is not valid any more. Open the database from the panel again.\n");
}

$token = $_GET['t'] ?? '';
if (!is_string($token) || preg_match('/^[0-9a-f]{32}$/', $token) !== 1) {
    acp_fail();
}

// Taking the file by renaming it lets one visitor win, once.
$file = ACP_RUN . '/' . $token . '.json';
$taken = $file . '.used';
if (!@rename($file, $taken)) {
    acp_fail();
}
$raw = @file_get_contents($taken);
@unlink($taken);
$login = is_string($raw) ? json_decode($raw, true) : null;
if (!is_array($login) || !isset($login['expires']) || !is_int($login['expires']) || $login['expires'] < time()) {
    acp_fail();
}
foreach (['engine', 'user', 'password', 'db'] as $key) {
    if (!isset($login[$key]) || !is_string($login[$key])) {
        acp_fail();
    }
}
if (!in_array($login['engine'], ['mariadb', 'postgresql'], true)) {
    acp_fail();
}

// The panel leaves the same token as a cookie in the browser that asked. A
// link somebody else made arrives without it, and then a click is asked for.
$mine = isset($_COOKIE['acp_db_open']) && is_string($_COOKIE['acp_db_open'])
    && hash_equals($token, $_COOKIE['acp_db_open']);
if ($mine) {
    setcookie('acp_db_open', '', ['expires' => 1, 'path' => '/acp-login.php']);
}

header('Content-Type: text/html; charset=utf-8');
header('Cache-Control: no-store');
header('Referrer-Policy: no-referrer');
header('X-Frame-Options: DENY');
header('X-Content-Type-Options: nosniff');

$data = json_encode(
    [
        'tool' => ACP_TOOL,
        'engine' => $login['engine'],
        'user' => $login['user'],
        'password' => $login['password'],
        'db' => $login['db'],
        'direct' => $mine,
    ],
    JSON_HEX_TAG | JSON_HEX_AMP | JSON_HEX_APOS | JSON_HEX_QUOT | JSON_THROW_ON_ERROR
);
?>
<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>ACpalius</title>
<style>body{font:16px/1.5 system-ui,sans-serif;margin:3rem auto;max-width:34rem;padding:0 1rem;color:#0d1b2a}</style>
</head>
<body>
<?php if ($mine): ?>
<p id="state">Opening <strong><?= htmlspecialchars($login['db'], ENT_QUOTES) ?></strong>…</p>
<?php else: ?>
<p id="state">Open the database <strong><?= htmlspecialchars($login['db'], ENT_QUOTES) ?></strong>?</p>
<p><button id="go" type="button">Sign in</button></p>
<?php endif; ?>
<script>
(async () => {
  const login = <?= $data ?>;
  const state = document.getElementById('state');
  // A link alone must not sign anybody in: somebody else may have made it.
  if (!login.direct) {
    const go = document.getElementById('go');
    await new Promise((resolve) => go.addEventListener('click', resolve, { once: true }));
    go.remove();
    state.textContent = 'Signing in…';
  }
  const fail = () => {
    state.textContent = 'The sign-in did not work. Open the database from the panel again.';
  };
  const post = (action, fields) => {
    const form = document.createElement('form');
    form.method = 'post';
    form.action = action;
    for (const [name, value] of fields) {
      const input = document.createElement('input');
      input.type = 'hidden';
      input.name = name;
      input.value = value;
      form.appendChild(input);
    }
    document.body.appendChild(form);
    form.submit();
  };
  try {
    if (login.tool === 'adminer') {
      const postgres = login.engine === 'postgresql';
      const server = postgres ? '127.0.0.1:5432' : 'localhost';
      const query = (postgres ? 'pgsql=' : 'server=') + encodeURIComponent(server)
        + '&username=' + encodeURIComponent(login.user) + '&db=' + encodeURIComponent(login.db);
      // The login page carries the token of this session.
      const page = await fetch('/?' + query, { credentials: 'same-origin' });
      const doc = new DOMParser().parseFromString(await page.text(), 'text/html');
      const token = doc.querySelector('input[name="token"]');
      if (!token) { fail(); return; }
      post('/?' + query, [
        ['auth[driver]', postgres ? 'pgsql' : 'server'],
        ['auth[server]', server],
        ['auth[username]', login.user],
        ['auth[password]', login.password],
        ['auth[db]', login.db],
        ['token', token.value],
      ]);
    } else {
      const page = await fetch('/index.php?route=/', { credentials: 'same-origin' });
      const doc = new DOMParser().parseFromString(await page.text(), 'text/html');
      const form = doc.querySelector('form#login_form') || doc.querySelector('form[name="login_form"]');
      if (!form) { fail(); return; }
      const fields = [];
      form.querySelectorAll('input[type="hidden"]').forEach((input) => {
        if (input.name !== 'route') { fields.push([input.name, input.value]); }
      });
      fields.push(['pma_username', login.user], ['pma_password', login.password]);
      post('/index.php?route=/database/structure&db=' + encodeURIComponent(login.db), fields);
    }
  } catch (error) {
    fail();
  }
})();
</script>
<noscript><p>This page needs JavaScript to sign in.</p></noscript>
</body>
</html>
