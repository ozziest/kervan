-- Which tags a post has: one row per link (src/tables/post_tags.rs). A post has a tag at most
-- once (UNIQUE); the index serves "the posts of a tag" (?q={"tags.name":..}).
CREATE TABLE post_tags (
    id BIGINT AUTO_INCREMENT PRIMARY KEY,
    post_id BIGINT NOT NULL REFERENCES posts (id),
    tag_id BIGINT NOT NULL REFERENCES tags (id),
    created_at DATETIME(6) NOT NULL,
    UNIQUE (post_id, tag_id)
);
CREATE INDEX post_tags_tag_id ON post_tags (tag_id);
