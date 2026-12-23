CREATE TABLE class_docker_defaults (
    class_id uuid PRIMARY KEY REFERENCES classes(id) ON DELETE CASCADE,
    image text NOT NULL
);

CREATE TABLE assignment_repository_setups (
    assignment_id uuid PRIMARY KEY REFERENCES assignments(id) ON DELETE CASCADE,
    github_repository text NOT NULL,
    commit_sha text NOT NULL CHECK (commit_sha ~ '^[0-9a-f]{40}$'),
    docker_image text,
    test_target text NOT NULL,
    file_mappings jsonb NOT NULL
);

UPDATE assignment_grading_configs SET enabled = false WHERE enabled;
