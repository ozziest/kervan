-- Soft delete for posts: DELETE /posts/{id} sets deleted_at; /force removes the row.
ALTER TABLE posts ADD COLUMN deleted_at TIMESTAMPTZ;
