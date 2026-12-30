-- Each delete fires its payload cleanup trigger atomically.
DELETE FROM tmdb_fetched WHERE (kind,tmdb) IN (SELECT kind,tmdb FROM stale_details);
DELETE FROM list_fetched WHERE tmdb IN (SELECT tmdb FROM stale_list);
