CREATE TABLE assignment_grading_configs (
    assignment_id uuid PRIMARY KEY REFERENCES assignments(id) ON DELETE CASCADE,
    suite jsonb NOT NULL,
    enabled boolean NOT NULL DEFAULT false,
    runtime_image text
);

ALTER TABLE grading_jobs
    ADD COLUMN suite jsonb,
    ADD COLUMN submission_file_ids uuid[],
    ADD COLUMN result_summary text,
    ADD COLUMN reference_run boolean NOT NULL DEFAULT false,
    ADD COLUMN all_tests_passed boolean,
    ADD COLUMN runtime_image text;
