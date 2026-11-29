-- PR size report per review (bucket, changed lines/files, suggested split).
ALTER TABLE reviews ADD COLUMN size_report JSONB;
