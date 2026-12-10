# Security

## What the server is, and what it trusts

The server shows a static site to the people of one Google Workspace domain, behind a Google login, and replaces the
site with the one a publication brings. It generates nothing: the site arrives ready.

**Whoever can publish is trusted with the content.** A publication is shown as it arrives, scripts included: a page can
run script in the browser of everyone who opens it. That script cannot read the session cookie and cannot reach another
site (see the policy below), but it can read every other page of the site as that person.

## What the server holds

- **In `data_dir`**: the published sites, in `sites/`, and `current`, the link to the one being served. Two sites are
  kept, the one being served and the one before it. Files are written 0600 and directories 0700.
- **In the configuration file**: the OAuth client secret and the publish token. The server refuses to start when every
  user of the machine can read it.
- **In memory**: the key that signs the sessions, new at every start.
- **Not held**: any list of users or record of the pages read. A session is only a signed email and expiry in the
  browser. Sign-ins and refused logins are logged with the email; publications are logged without the token.

## Who can do what

| Who | Can | Cannot, or only within these bounds |
| --- | --- | --- |
| Anyone who reaches the server | reach `/login`, `/oidc/callback`, `/logout` and `PUT /api/site` | read any page or asset: everything else needs the login. Make the server read a publication: the token is checked first |
| Whoever is signed in with an account of `login.domain` | read every page: there are no roles | change anything: the site has no write operation |
| Whoever holds the publish token | replace the whole site | read back what the server holds; write outside the directory of the new site: an archive with a path outside it, a link or a device is refused whole; publish more than 64 MB gzipped, 512 MB unpacked or 20000 files; publish a site without `index.html`; sign in |
| The reverse proxy | see in clear the session cookies, the publish token and the pages; it ends TLS | (it is trusted: the server speaks plain HTTP, trusts no forwarded header, and builds the login redirect from `public_url`) |
| Google, as the identity provider | sign in whoever controls an account of the Workspace domain, or the domain itself | sign in an account outside `login.domain`: `domain` is required, and the `hd` claim of the ID token must match it |

Every response says `nosniff`, sends no referrer and may be kept only by the browser, which asks again before showing
it. Every page carries a Content-Security-Policy that runs only the site's own scripts and, by their hash, the inline
scripts of that very page, loads images, styles and fonts only from the site, and cannot be framed.

## Known limits

- A session cannot be revoked: an account removed from the Workspace domain keeps reading until its cookie expires,
  12 hours at most, or until the server restarts.
- Signing out ends the session of the site, not the one of Google: signing in again asks only to choose the account.
- The ID token comes straight from Google over TLS, so its signature is not checked (OpenID Connect Core 1.0, 3.1.3.7);
  its issuer, audience, expiry, verified email and domain are.
