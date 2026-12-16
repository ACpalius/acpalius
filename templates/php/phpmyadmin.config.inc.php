<?php
// Managed by ACpalius. Generated; manual changes are overwritten.
$cfg['blowfish_secret'] = '{{ secret }}';

$i = 1;
$cfg['Servers'][$i]['auth_type'] = 'cookie';
// The local socket: this server's own MariaDB, nothing else.
$cfg['Servers'][$i]['host'] = 'localhost';
$cfg['Servers'][$i]['compress'] = false;
$cfg['Servers'][$i]['AllowNoPassword'] = false;
$cfg['Servers'][$i]['AllowRoot'] = false;

$cfg['AllowArbitraryServer'] = false;
$cfg['LoginCookieValidity'] = 1800;
$cfg['TempDir'] = '/tmp';
$cfg['VersionCheck'] = false;
$cfg['SendErrorReports'] = 'never';
$cfg['ShowServerInfo'] = false;
$cfg['CheckConfigurationPermissions'] = false;
