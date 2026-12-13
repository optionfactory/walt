# walt

Serves a static site behind an OIDC login, and replaces it with the site a publication brings.

Walt is the dog of the jail of Phatt Island, in Monkey Island 2: LeChuck's Revenge: the one that holds the key of the
cell.

It knows nothing about how the site is made: the output of mdBook, Hugo, Zola or a directory of hand-written HTML are
the same to it. It is one static binary with one configuration file and one directory of data; it speaks plain HTTP and
goes behind a reverse proxy that terminates TLS. What it holds, who can do what with it and its limits are in
[SECURITY.md](SECURITY.md).

## Configuration

`walt [configuration file]`; the file defaults to `walt.conf.json` in the working directory (`walt --version` prints
the version, `walt --help` the usage):

```json
{
  "address": "127.0.0.1",
  "port": 8000,
  "data_dir": "data",
  "publish_token": "{{A LONG RANDOM STRING}}",
  "login": {
    "issuer": "https://accounts.google.com",
    "client_id": "{{ID}}.apps.googleusercontent.com",
    "client_secret": "{{SECRET}}",
    "public_url": "https://pages.example.com",
    "auth_params": {
      "hd": "example.com",
      "prompt": "select_account"
    },
    "allow": "claims.email_verified == true && 'hd' in claims && claims.hd == 'example.com'"
  }
}
```

Every top-level field is optional: the server binds to `127.0.0.1:8000`, keeps the sites in `data`, refuses every
publication without `publish_token` and, without `login`, serves the site to anyone who reaches it (it says so at
start). Within `login` (`oidc_login::Config`), `issuer`, `client_id`, `client_secret`, `public_url` and `allow` are
required: `allow` is a CEL expression evaluated against `claims`, failing closed on missing claims or errors. The file
holds the login secret and the publish token: the server refuses to start when every user of the machine can read it.
Unknown fields are refused, so that a misspelled `login` cannot serve the site without it.

## Login

Login is handled by [`oidc-login`](https://github.com/optionfactory/oidc-login). With `login`, every page and asset
requires an account allowed by `login.allow`: discovery from `<issuer>/.well-known/openid-configuration`, authorization
code flow with PKCE (`S256`), `state` and `nonce`, then a session cookie valid for 12 hours by default
(`__Host-walt_session`), signed with a key generated at every start (a restart signs everyone out). A request without a
session goes to the identity provider and comes back to the page it asked for.

Configure one authorized redirect URI on the OIDC client: `<public_url>/oidc/callback`. `/login` starts the login,
`/logout` signs out.

## Publishing

A publication is the whole site as a gzipped tar, with `index.html` at its root, sent with the publish token:

```bash
tar czf - -C site . | curl -sSf -X PUT -H "Authorization: Bearer $PUBLISH_TOKEN" --data-binary @- https://pages.example.com/api/site
```

The server unpacks it next to the site it is serving and switches to it in one step, only once it is whole: nobody is
served half of the old site and half of the new one, and a refused publication changes nothing. The site served before
stays on disk; the older ones are removed. A publication takes at most 64 MB gzipped, 512 MB unpacked and 20000 files;
the reverse proxy must let through a body of that size.

A path that is not in the site answers with the `404.html` of the site.

## Scripts and styles of the site

Every page is sent with a Content-Security-Policy that loads scripts, styles, images and fonts only from the site
itself. The inline scripts of a page run, each allowed by its hash; a script, a font or an image from another host does
not load. A site that takes its fonts or its scripts from a content delivery network has to carry them itself.

## Building

```bash
make build-release
```

It writes the binary to `target/x86_64-unknown-linux-musl/release/walt` (the `x86_64-unknown-linux-musl`
target of Rust is needed: `rustup target add x86_64-unknown-linux-musl`). `make test` runs the tests, `make run` starts
the server with the `walt.conf.json` of the working directory.
`make check-updates` lists the dependencies that have a newer version (it needs `cargo-edit`).

The binary of each version is in the [releases](https://github.com/optionfactory/walt/releases), as
`walt-linux-amd64-musl` with its `SHA256SUMS`: `make publish-github` builds it and publishes it as the version in
`Cargo.toml`. Outbound OIDC TLS connections verify certificates against the `webpki-roots` built into the binary.
