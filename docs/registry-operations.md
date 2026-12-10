# Operating the public theme directory

The Vercel project serves the theme browser at `/themes/` and runs the Node handler at `/api/themes`. PostgreSQL holds the listing, theme files, ownership hashes, reports and write counters. Theme downloads read the stored bytes. The handler never opens an uploaded path or runs a file.

## Set up a deployment

1. Create a PostgreSQL database for this deployment. Give the application's login permission to connect, create tables in its default schema, and read and write them. A dedicated database and login keep production independent of preview and test data.
2. Set `DATABASE_URL` in Vercel's server environment to the provider's PostgreSQL connection string. Use the provider's pooled endpoint and TLS configuration. The handler opens up to four connections per warm instance.
3. Generate a random moderation secret, store it in your password manager and set it as `REGISTRY_ADMIN_TOKEN` in the server environment. Only give moderators access to it. Rotate it by replacing the value and redeploying.
4. Deploy the repository root using Vercel's Node 24 runtime and the checked-in `vercel.json`. Vercel installs dependencies with `npm ci`, builds the static site into `dist/`, and discovers `api/themes.js` as a function. Redeploy after changing environment variables.
5. Open `/api/themes`. The first request creates four tables in a transaction. Concurrent cold starts coordinate using a PostgreSQL advisory lock. An empty database returns `{"themes":[]}`. HTTP 503 indicates an unavailable directory. Check database reachability, TLS, connection limits and schema permissions. Take and restore provider backups of the entire database, including binary assets and token hashes.

## Publish and update

Clients POST JSON to the same endpoint. A publish request includes `action: "publish"`, a unique slug, `rights: true` and a bundle. The bundle has a `files` array containing objects with a flat filename in `name` and standard padded base64 in `data`. The publisher must hold distribution rights for every included file and exclude commercial recordings and private music. The acknowledgement timestamp is recorded on every version. Rights declarations and reports require human judgment about ownership.

An anonymous creation returns HTTP 201 with the slug, version 1 and a 256-bit edit token. Keep the token private. Only its SHA-256 digest is stored. Send the token with subsequent publishes to atomically replace the bundle and increment the version. The administrator token authorizes removals only. A lost owner token cannot be recovered from the database.

`GET /api/themes` lists slug, name and version. `GET /api/themes?slug=example` downloads the current bundle. Responses use JSON and disable caching, including the one-time token response. Store secrets outside analytics, URLs, request-body logs and theme bundles.

## File limits

The API accepts up to 40 files including the required UTF-8 `theme.toml` (256 KiB maximum). Files together must fit in 2 MiB decoded. The JSON request body fits within 3 MiB. Filenames start with an ASCII letter or digit, use only letters, digits, dots, underscores and hyphens, and measure at most 128 characters. Windows device names, trailing dots, repeated names ignoring case and Persona's private override filenames are rejected.

Use a 1–64 character slug made of lowercase ASCII letters and digits with single hyphens between groups. Windows device names are reserved. Use a single-line theme name of at most 120 Unicode code points. Provide a `dark` or `light` palette, with `panel` and `text` in each one. Publish known Feather settings with valid types and ranges.

Include only the pictures and audio the manifest references, using matching filename case. Pictures must be PNG or JPEG up to 8192 pixels per side. Audio must be MP3, Ogg Vorbis, FLAC or WAV. The server verifies image data, audio format and technical stream information. The publicly downloadable bundle includes the manifest comments and embedded media metadata. Publishers should review both before upload.

## Moderate a report

A visitor reports a slug using the Report action or by POSTing `{"action":"report","slug":"example"}`. Review reports in PostgreSQL with this query.

```sql
SELECT r.slug, r.version, r.reports, r.last_report_at, t.version AS current_version,
       t.removed_at
FROM feather_theme_reports AS r
JOIN feather_themes AS t USING (slug)
ORDER BY r.last_report_at DESC;
```

Each count describes reports against a specific version. Inspect the currently published version before deciding whether to remove it. Submitting a report leaves the listing visible.

Use the site's removal form over HTTPS, or POST JSON with `action: "remove"`, the slug and the administrator token in the `token` field. The owner's edit token also authorizes removal. Removal deletes the files and clears the name and ownership hash atomically. It retains the slug, version and report counts. The slug stays reserved so installed themes cannot acquire a different publisher.

All POST attempts share a PostgreSQL limit of 30 per client address in a one-hour window. The server uses Vercel's platform address header in production and the socket peer for direct local requests. Expired address hashes are pruned during writes. A rate-limited client receives HTTP 429 with a retry interval.

## Verify locally

Use Node 24+, npm, PostgreSQL server binaries and FFmpeg on PATH. On Windows the suite defaults to `C:/Program Files/PostgreSQL/16/bin`. Set `PG_BIN` to select another PostgreSQL bin directory. On Unix, run as a regular user so `initdb` can start the cluster.

```sh
npm ci
npm run test:registry
```

The tests create a password-protected, disposable PostgreSQL cluster on loopback at a temporary port, start the real handler over HTTP, and exercise creation, concurrent updates and initialization, byte-for-byte downloads, owner and moderator removal, shared rate limits and an offline database. Audio fixtures are generated from the repository's interaction cue. The suite stops its cluster and removes its temporary files on exit.
