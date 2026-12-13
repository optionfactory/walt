# Security

## What the server is, and what it trusts

The server shows a static site behind an OIDC login (via [`oidc-login`](https://github.com/optionfactory/oidc-login/blob/master/SECURITY.md)),
and replaces the site with the one a publication brings. It generates nothing: the site arrives ready.

**Whoever can publish is trusted with the content.** A publication is shown as it arrives, scripts included: a page can
run script in the browser of everyone who opens it. That script cannot read the session cookie and cannot reach another
site (see the policy below), but it can read every other page of the site as that person.

## What the server holds

- **In `data_dir`**: the published sites, in `sites/`, and `current`, the link to the one being served. Two sites are
  kept, the one being served and the one before it. Files are written 0600 and directories 0700.
- **In the configuration file**: the OAuth client secret (and optional `session_secret`) and the publish token. The
  server refuses to start when every user of the machine can read it.
- **In memory**: the key that signs the sessions, new at every start (unless `login.session_secret` is configured).
- **Not held**: any list of users or record of the pages read. A session is only a signed identity and expiry in the
  browser. Sign-ins and refused logins are logged with the user identity; publications are logged without the token.

## Who can do what

| Who | Can | Cannot, or only within these bounds |
| --- | --- | --- |
| Anyone who reaches the server | reach `/login`, `/oidc/callback`, `/logout` and `PUT /api/site` | read any page or asset: everything else needs the login. Make the server read a publication: the token is checked first |
| Whoever is signed in and accepted by `login.allow` | read every page: there are no roles | change anything: the site has no write operation |
| Whoever holds the publish token | replace the whole site | read back what the server holds; write outside the directory of the new site: an archive with a path outside it, a link or a device is refused whole; publish more than 64 MB gzipped, 512 MB unpacked or 20000 files; publish a site without `index.html`; sign in |
| The reverse proxy | see in clear the session cookies, the publish token and the pages; it ends TLS | (it is trusted: the server speaks plain HTTP, trusts no forwarded header, and builds the login redirect from `public_url`) |
| The OIDC identity provider | sign in whoever controls an account whose claims satisfy `login.allow` | sign in an account that fails `login.allow`, or fails `iss`, `aud`, `azp`, `exp`, `nbf`, `sub`, or `nonce` checks |

Every response says `nosniff`, sends no referrer and (apart from auth routes, which send `no-store`) may be kept only by
the browser, which asks again before showing it. Every site page carries a Content-Security-Policy that runs only the
site's own scripts and, by their hash, the inline scripts of that very page, loads images, styles and fonts only from
the site, and cannot be framed.

## Known limits

- A session cannot be revoked: an account removed from the identity provider keeps reading until its cookie expires,
  12 hours at most by default, or until the server restarts.
- Signing out ends the session of the site, not the one of the identity provider.
- The ID token comes straight from the provider's token endpoint over TLS (`webpki-roots`), so its signature is not
  checked (OpenID Connect Core 1.0, 3.1.3.7); its issuer, audience, `azp`, expiry, `nbf`, subject, and `nonce` are.
