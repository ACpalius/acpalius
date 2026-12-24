<?php
// Runs before every page of the database manager and notes that it is in use,
// so the daemon can switch it off after a while of nobody using it.
//
// The loopback port is open to every process of the server; only the panel's
// HTTPS front, which checks the login, knows the secret.
$acp_secret = @file_get_contents(__DIR__ . '/front-secret');
$acp_given = $_SERVER['HTTP_X_ACP_FRONT'] ?? '';
if (!is_string($acp_secret) || $acp_secret === '' || !hash_equals($acp_secret, $acp_given)) {
    http_response_code(403);
    exit('Open the database manager from the panel.');
}
@touch('/run/acpalius-dbadmin/last-use');
