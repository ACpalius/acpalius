<?php
declare(strict_types=1);

// ACpalius database manager: Adminer, kept to this server's own databases.
//
// Adminer lets a visitor type any server name into its login form. This page
// is open to whoever can reach the port, so before Adminer reads anything the
// target is held to this machine's MariaDB socket and PostgreSQL port.
// Adminer itself lives outside the web root, so nothing can reach it without
// passing here.

const ACP_ALLOWED = [
    'server' => ['', 'localhost'],
    'pgsql' => ['127.0.0.1:5432', '127.0.0.1'],
];

function acp_refuse(): never
{
    http_response_code(403);
    header('Content-Type: text/plain; charset=utf-8');
    exit("This server is not allowed here.\n");
}

// Every way Adminer is told which kind of server to use.
foreach (['server', 'pgsql', 'sqlite', 'sqlite2', 'mssql', 'oracle', 'mongo', 'elastic', 'clickhouse', 'firebird', 'simpledb', 'imap'] as $key) {
    if (!array_key_exists($key, $_GET)) {
        continue;
    }
    $value = $_GET[$key];
    if (!isset(ACP_ALLOWED[$key]) || !is_string($value) || !in_array($value, ACP_ALLOWED[$key], true)) {
        acp_refuse();
    }
}

if (array_key_exists('auth', $_POST)) {
    $auth = $_POST['auth'];
    if (!is_array($auth)) {
        acp_refuse();
    }
    $driver = $auth['driver'] ?? 'server';
    $server = $auth['server'] ?? '';
    if (!is_string($driver) || !is_string($server) || !isset(ACP_ALLOWED[$driver]) || !in_array($server, ACP_ALLOWED[$driver], true)) {
        acp_refuse();
    }
}

header('X-Frame-Options: DENY');
header('Referrer-Policy: no-referrer');
header('X-Content-Type-Options: nosniff');

require __DIR__ . '/../adminer.php';
