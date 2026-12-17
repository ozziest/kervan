-- A calendar day, no time zone: the same birthday everywhere.
ALTER TABLE users ADD COLUMN birthday DATE;
