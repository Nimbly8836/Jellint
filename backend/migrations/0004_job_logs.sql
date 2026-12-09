-- Persist step-by-step live execution logs for each task in Tasks Center
ALTER TABLE activity_jobs ADD COLUMN logs TEXT NOT NULL DEFAULT '';
