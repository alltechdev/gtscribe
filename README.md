# gtscribe dictation for Discourse

A theme component that adds a microphone button to the composer. Speech is
streamed to your own `gtscribe-server` and the text appears at the cursor as
you speak.

## Install

1. Run `gtscribe-server` somewhere your forum's users can reach over HTTPS,
   allowing your forum's origin:

   ```bash
   gtscribe-server --listen 127.0.0.1:8787 --allow-origin https://forum.example --format
   ```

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

Audio goes from the browser to your relay and from there to Google. Tell
your users.

If a session fails after text appeared, the last partial text stays in the
editor (it was never confirmed by a final result) and an error is shown.

## Status

Written, not yet run inside a Discourse instance. See the project roadmap.
