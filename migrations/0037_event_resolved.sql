-- An administrator marked a warning as solved: events of the same source and
-- message up to this one are history; a later one is a new problem.
CREATE TABLE event_resolved (
    source TEXT NOT NULL,
    message TEXT NOT NULL,
    up_to_id INTEGER NOT NULL,
    PRIMARY KEY (source, message)
);
