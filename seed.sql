-- Local development only. Run after Loco migrations.
-- This resets all users and their dependent data, including uploads and grading history.
BEGIN;

TRUNCATE TABLE assignments, class_memberships, classes, uploaded_files, users
    RESTART IDENTITY CASCADE;

-- All six accounts use test_password, as in src/fixtures/users.yaml.
INSERT INTO users (pid, username, email, name, role, password, api_key)
SELECT pid::uuid, username, username || '@example.com', username, role::user_role,
       '$argon2id$v=19$m=19456,t=2,p=1$XBFwBY52C9SpzkxON1OTLg$djDqZQvzxFKc9HOCWyZfKy+RlFTs0BJFSkcw/Tos14c',
       'lo-dev-' || username
FROM (VALUES
    ('00000000-0000-0000-0000-000000000001', 'admin01',      'admin'),
    ('00000000-0000-0000-0000-000000000002', 'instructor01', 'instructor'),
    ('00000000-0000-0000-0000-000000000003', 'ta01',         'ta'),
    ('00000000-0000-0000-0000-000000000004', 'student01',    'student'),
    ('00000000-0000-0000-0000-000000000005', 'student02',    'student'),
    ('00000000-0000-0000-0000-000000000021', 'apitest01',    'student')
) AS account(pid, username, role);

INSERT INTO classes (pid, title, description, term, owner_id, created_by, modified_by)
SELECT course.pid::uuid, course.title, course.description, 'Spring 2027', u.id, u.id, u.id
FROM (VALUES
    ('20000000-0000-0000-0000-000000000001', 'Intro to Rust',
     'Foundations of Rust programming for backend development.'),
    ('20000000-0000-0000-0000-000000000002', 'Web Systems',
     'Server-side web architecture and APIs.')
) AS course(pid, title, description)
CROSS JOIN users u
WHERE u.username = 'instructor01';

INSERT INTO class_memberships (pid, class_id, user_id, role)
SELECT m.pid::uuid, c.id, u.id, m.role::class_membership_role
FROM (VALUES
    ('30000000-0000-0000-0000-000000000001', '20000000-0000-0000-0000-000000000001', 'ta01',      'ta'),
    ('30000000-0000-0000-0000-000000000002', '20000000-0000-0000-0000-000000000001', 'student01', 'student'),
    ('30000000-0000-0000-0000-000000000003', '20000000-0000-0000-0000-000000000001', 'student02', 'student'),
    ('30000000-0000-0000-0000-000000000004', '20000000-0000-0000-0000-000000000002', 'student01', 'student')
) AS m(pid, class_pid, username, role)
JOIN classes c ON c.pid = m.class_pid::uuid
JOIN users u ON u.username = m.username;

INSERT INTO assignments (pid, class_id, title, description, due_at, deadline_type, points, created_by, modified_by)
SELECT a.pid::uuid, c.id, a.title, a.description, NOW() + a.due_in, 'soft_deadline', a.points,
       c.owner_id, c.owner_id
FROM (VALUES
    ('40000000-0000-0000-0000-000000000001', '20000000-0000-0000-0000-000000000001',
     'Ownership and Borrowing', 'Practice references, lifetimes, and ownership transfer.', INTERVAL '7 days', 100),
    ('40000000-0000-0000-0000-000000000002', '20000000-0000-0000-0000-000000000001',
     'Error Handling', 'Build a CLI with robust Result-based error handling.', INTERVAL '14 days', 50),
    ('40000000-0000-0000-0000-000000000003', '20000000-0000-0000-0000-000000000002',
     'HTTP Middleware', 'Implement request logging and auth middleware in Axum.', INTERVAL '10 days', 100)
) AS a(pid, class_pid, title, description, due_in, points)
JOIN classes c ON c.pid = a.class_pid::uuid;

COMMIT;
