-- A database's user can be named apart from the database. Until now it was
-- always the same name, so what is stored is already unique per engine.
CREATE UNIQUE INDEX databases_user ON databases (engine, db_user);
