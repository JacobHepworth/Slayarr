DELETE FROM extras WHERE NOT EXISTS(SELECT 1 FROM seen_extra x WHERE x.path=extras.path);
INSERT INTO extras(media_id,path,extension,kind,tags)
SELECT m.id,x.path,x.extension,x.kind,x.tags FROM seen_extra x
LEFT JOIN remap r ON r.old=x.key JOIN media m ON m.key=coalesce(r.new,x.key)
WHERE m.path IS NOT NULL
 AND substr(m.path,1,length(x.folder)+1) IN (x.folder||'/',x.folder||char(92))
 AND instr(replace(substr(m.path,length(x.folder)+2),char(92),'/'),'/')=0
ON CONFLICT(path) DO UPDATE SET media_id=excluded.media_id,tags=excluded.tags
WHERE extras.media_id<>excluded.media_id OR extras.tags<>excluded.tags;
DELETE FROM extras WHERE NOT EXISTS (
 SELECT 1 FROM media m JOIN seen_extra x ON x.path=extras.path
 LEFT JOIN remap r ON r.old=x.key
 WHERE m.id=extras.media_id AND m.key=coalesce(r.new,x.key) AND m.path IS NOT NULL
 AND substr(m.path,1,length(x.folder)+1) IN (x.folder||'/',x.folder||char(92))
 AND instr(replace(substr(m.path,length(x.folder)+2),char(92),'/'),'/')=0
);
