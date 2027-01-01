-- Memcached is on by default for PHP sites. A site whose account has a memory
-- ceiling is left as it is: turning it on could put the account over it.
UPDATE sites SET memcached_mb = 64
 WHERE kind IN ('php', 'wordpress') AND memcached_mb = 0
   AND NOT EXISTS (SELECT 1 FROM user_sites us JOIN users u ON u.id = us.user_id
                    WHERE us.site_id = sites.id AND u.role != 'admin' AND u.budget_memory_mb > 0);
