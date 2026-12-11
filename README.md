# gtscribe dictation for Discourse

A theme component that adds a dictation button to the composer: speak, and
the text appears at the cursor as you speak, punctuated, in each member's
own language.

## On JTech Forums

Made for [JTech Forums](https://forums.jtechforums.org), and ready to use
there with nothing to set up: it talks to the public gtscribe relay
(`wss://gtscribe.alltech.dev/ws`), which accepts jtechforums.org and gives
every session everything it has: punctuation in 17 languages, grammar fixes
in English, capitals. Each member is understood in their own interface
language (Hebrew, English, Spanish and the rest; the **locale** setting
fixes one language for everyone instead).

Install: Admin → Customize → Themes → Components → Install → From a git
repository → `https://github.com/alltechdev/discourse-gtscribe`, then add
the component to the JTech theme (or whichever theme the forum uses). To
update later: the component's **Check for updates**, then **Update**.

## On another forum

The public relay only accepts JTech Forums. Run a relay of your own and put
its address in **relay url**:

1. Run `gtscribe-server` somewhere your forum's users can reach over HTTPS,
   allowing your forum's origin:

   ```bash
   gtscribe-server --listen 127.0.0.1:8787 --allow-origin https://forum.example --punctuate --grammar
   ```

   `--punctuate` adds punctuation and capitals (English; add
   `--punctuation-model he=models/punct-he.bin` and the like for each other
   language your members speak), `--grammar` fixes certain grammar slips in
   English, and `--auto-stop 2` ends a dictation by itself after two seconds
   of quiet.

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
   git repository, with URL `https://github.com/alltechdev/discourse-gtscribe`.
   That repository is published from this folder once the component's tests
   have passed in a real Discourse (plain, and with JtechTools and its JTech
   theme), so updating the component always gets a tested version. (Forums
   that installed from the `discourse-component` branch of
   `alltechdev/gtscribe` keep getting the same updates there.)
3. In the component's settings, set **relay url** to
   `wss://forum.example/gtscribe/ws` and add the component to your theme.
   Members are understood in their own interface language; set **locale**
   to fix one for everyone (for example `es_ES`). **clean** (off by
   default) leaves stutters and fillers ("the the", "you know") out of the
   final text.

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
