-- Resolve an authored pin below its owning definition. A generated cell can
-- occupy multiple path segments. Its longest matching spelling wins.
WITH RECURSIVE
spelling(owner, name, child, prefix) AS (
    SELECT owner, name, child, name FROM cell
    UNION ALL
    SELECT owner, name, child, physical_name FROM cell WHERE physical_name <> name
),
walk(owner, rest, address) AS (
    VALUES (?1, ?2, '')
    UNION ALL
    SELECT s.child, substr(w.rest, length(s.prefix) + 2),
           CASE WHEN w.address = '' THEN s.name ELSE w.address || '/' || s.name END
    FROM walk w JOIN spelling s ON s.owner = w.owner
    WHERE w.rest <> '' AND s.prefix = (
        SELECT p.prefix FROM spelling p
        WHERE p.owner = w.owner AND
            (w.rest = p.prefix OR substr(w.rest, 1, length(p.prefix) + 1) = p.prefix || '/')
        ORDER BY length(p.prefix) DESC LIMIT 1
    )
)
SELECT w.address, p.terminal FROM walk w
LEFT JOIN physical_port p ON p.owner = w.owner AND p.pin = ?3
WHERE w.rest = ''
