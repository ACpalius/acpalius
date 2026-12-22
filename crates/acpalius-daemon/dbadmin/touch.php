<?php
// Runs before every page of the database manager and notes that it is in use,
// so the daemon can switch it off after a while of nobody using it.
@touch('/run/acpalius-dbadmin/last-use');
