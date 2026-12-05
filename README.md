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

2. In Discourse: Admin → Customize → Themes → Components → Install → from a
   git repository, using this directory of the repository.
3. In the component's settings, set **relay url** to
   `wss://forum.example/gtscribe/ws` and add the component to your theme.
   Set **locale** if your forum is not in English (for example `es_ES`).

Audio goes from the browser to your relay and from there to Google. Tell
your users.

If a session fails after text appeared, the last partial text stays in the
editor (it was never confirmed by a final result) and an error is shown.

## Status

Written, not yet run inside a Discourse instance. See the project roadmap.
The microphone capture (the part that turns the browser's 44.1 or 48 kHz
audio into 16 kHz) is the same code as in the relay's own client, which is
tested in real Chrome.
