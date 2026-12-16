<?php
// ACpalius one-time sign-in. The file removes itself before it does anything,
// so it works once; its random name is the secret.
if (!@unlink(__FILE__) || time() > {expires}) {
    http_response_code(404);
    exit;
}
require __DIR__ . '/wp-load.php';
$acpalius_admins = get_users(array('role' => 'administrator', 'number' => 1, 'orderby' => 'ID'));
if (!$acpalius_admins) {
    http_response_code(404);
    exit;
}
nocache_headers();
wp_set_auth_cookie($acpalius_admins[0]->ID, false);
wp_safe_redirect(admin_url());
exit;
