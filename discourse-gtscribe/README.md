# gtscribe dictation for Discourse

A theme component that adds a microphone button to the composer. Speech is
streamed to your own `gtscribe-server` and the text appears at the cursor as
you speak.

## Install

1. Run `gtscribe-server` somewhere your forum's users can reach over HTTPS,
   allowing your forum's origin:

   ```bash
   gtscribe-server --listen 127.0.0.1:8787 --allow-origin https://forum.example --punctuate --grammar
   ```

   `--punctuate` adds punctuation and capitals (English), `--grammar` fixes
   certain grammar slips in the final text, and `--auto-stop 2` ends a
   dictation by itself after two seconds of quiet. Leave them out for
   other languages and use `--format` (capitals only).

   and put it behind your reverse proxy, for example with nginx:

   ```nginx
   location /gtscribe/ {
       proxy_pass http://127.0.0.1:8787/;
       proxy_http_version 1.1;
       proxy_set_header Upgrade $http_upgrade;
       proxy_set_header Connection "upgrade";
       proxy_read_timeout 180s;
   }
   ```

2. In Discourse: Admin → Customize → Themes → Components → Install → From a
   git repository, with URL `https://github.com/alltechdev/gtscribe` and
   branch `discourse-component` (under the advanced options). That branch
   holds this folder at its root, which Discourse needs (it reads
   `about.json` from the root only, so installing `main` fails with "about.json
   does not exist"). It is published from this folder once the
   component's tests have passed in a real Discourse, so updating the
   component always gets a tested version.
3. In the component's settings, set **relay url** to
   `wss://forum.example/gtscribe/ws` and add the component to your theme.
   Set **locale** if your forum is not in English (for example `es_ES`).
   The default relay url is the public preview
   (`wss://gtscribe.alltech.dev/ws`), which accepts jtechforums.org only.

The button's icon is `microphone-lines` (setting **button icon**), not the
plain microphone, so it is told apart from a voice-message button such as
the one in the JTech theme of [JtechTools](https://github.com/TripleU613/JtechTools);
its tooltip says "Dictate (speech to text)". The component is tested with
JtechTools and the JTech theme as well as on plain Discourse.

Audio goes from the browser to your relay and from there to Google. Tell
your users.

If a session fails after text appeared, the last partial text stays in the
editor (it was never confirmed by a final result) and an error is shown.

## Status

Tested in a real Discourse (2026.12.0-latest) with real Chrome, on plain
Discourse and with JtechTools and its JTech theme, in both of the composer's
editors (the rich editor, now the default, and the Markdown
editor): live text appears at the cursor after any text already typed, the
final text is punctuated, and the posted topic carries exactly that text.
The test is `crates/gtscribe-server/tests/discourse.rs`; run it against a
forum with the component installed:

```bash
GTSCRIBE_LIVE=1 GTSCRIBE_DISCOURSE_URL=http://127.0.0.1:3000 \
GTSCRIBE_DISCOURSE_USER=admin GTSCRIBE_DISCOURSE_PASSWORD=... \
cargo test -p gtscribe-server --test discourse -- --test-threads=1
```

It needs an admin account: it points the component at a relay it starts
itself, and puts the old address back afterwards. It posts one topic per
editor and deletes it again.

In the rich editor, each new piece of text moves the focus back to the
composer (that editor takes text only through its own commands).
