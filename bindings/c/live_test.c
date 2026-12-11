/* Live test of the C API. usage: live_test <jfk.pcm>
 * Sends the public JFK recording to Google. Exit 0 only if everything passes. */
#include "gtscribe.h"
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

static const char *EXPECTED =
    "and so my fellow Americans ask not what your country can do for you ask "
    "what you can do for your country";

static int failures = 0;
#define CHECK(cond, what)                                                      \
  do {                                                                         \
    if (cond) printf("ok   %s\n", what);                                       \
    else { printf("FAIL %s\n", what); failures++; }                            \
  } while (0)

struct seen { int count; char last[512]; };

static void on_partial(const char *text, void *user) {
  struct seen *s = user;
  s->count++;
  snprintf(s->last, sizeof s->last, "%s", text);
}

/* For the settled-words check: the session and what its callback saw. */
struct settle { gts_session *session; int calls, max_settled, more_than_words, open_tail; };

static int count_words(const char *t) {
  int n = 0, in_word = 0;
  for (; *t; t++) {
    if (*t == ' ') in_word = 0;
    else if (!in_word) { in_word = 1; n++; }
  }
  return n;
}

/* Partial results punctuated with pauses placed by their position in the
 * audio. The session pointer arrives only when gts_session_start returns,
 * which can be after the first results. */
struct placed { gts_session *session; gts_live *live; int calls; double last_seconds; };

static void on_placed(const char *text, void *user) {
  struct placed *p = user;
  if (!p->session) return;
  double at = gts_session_audio_seconds(p->session);
  p->calls++;
  if (at > p->last_seconds) p->last_seconds = at;
  gts_string_free(gts_live_partial_at(p->live, text, at));
}

static void on_settle(const char *text, void *user) {
  struct settle *s = user;
  int settled = gts_session_settled_words(s->session), words = count_words(text);
  s->calls++;
  if (settled > s->max_settled) s->max_settled = settled;
  if (settled > words) s->more_than_words++;
  if (settled < words) s->open_tail++;
}

int main(int argc, char **argv) {
  if (argc != 2 && argc != 3) { fprintf(stderr, "usage: live_test <jfk.pcm> [punct-es.bin]\n"); return 2; }
  FILE *f = fopen(argv[1], "rb");
  if (!f) { perror("open"); return 2; }
  fseek(f, 0, SEEK_END);
  long len = ftell(f);
  fseek(f, 0, SEEK_SET);
  uint8_t *pcm = malloc((size_t)len);
  if (fread(pcm, 1, (size_t)len, f) != (size_t)len) return 2;
  fclose(f);
  printf("gtscribe %s, %ld PCM bytes\n", gts_version(), len);

  char *text = NULL, *error = NULL;
  struct seen seen = {0};
  gts_options opt = gts_options_default();
  opt.timeout_seconds = 60;

  /* One-shot. */
  int rc = gts_recognize(pcm, (size_t)len, 0, &opt, on_partial, &seen, &text, &error);
  CHECK(rc == GTS_OK && text && strcmp(text, EXPECTED) == 0, "one-shot transcript");
  CHECK(seen.count > 5 && strcmp(seen.last, EXPECTED) == 0, "one-shot partials");
  CHECK(error == NULL, "no error string on success");
  if (error) printf("     error: %s\n", error);
  gts_string_free(text);

  /* The same audio as a stereo WAV file in memory: converted, same text. */
  {
    size_t samples = (size_t)len / 2, data = samples * 4;
    uint8_t *wav = malloc(44 + data);
    static const uint8_t head[44] = {'R','I','F','F',0,0,0,0,'W','A','V','E','f','m','t',' ',16,0,0,0,
      1,0, 2,0, 0x80,0x3e,0,0, 0,0xfa,0,0, 4,0, 16,0, 'd','a','t','a',0,0,0,0};
    memcpy(wav, head, 44);
    wav[40] = (uint8_t)data; wav[41] = (uint8_t)(data >> 8); wav[42] = (uint8_t)(data >> 16); wav[43] = (uint8_t)(data >> 24);
    for (size_t i = 0; i < samples; i++) {
      memcpy(wav + 44 + i * 4, pcm + i * 2, 2);
      memcpy(wav + 44 + i * 4 + 2, pcm + i * 2, 2);
    }
    text = NULL;
    rc = gts_recognize(wav, 44 + data, 0, &opt, NULL, NULL, &text, &error);
    CHECK(rc == GTS_OK && text && strcmp(text, EXPECTED) == 0, "WAV buffer (stereo) transcript");
    gts_string_free(text);
    /* A WAV in a form that cannot be read is an error with a reason. */
    wav[20] = 2; /* ADPCM */
    text = NULL;
    rc = gts_recognize(wav, 44 + data, 0, &opt, NULL, NULL, &text, &error);
    CHECK(rc != GTS_OK && error && strstr(error, "unsupported WAV"), "unreadable WAV says why");
    gts_string_free(error);
    error = NULL;
    free(wav);
  }

  /* Pre-connect, then a session that can use the open connections. */
  rc = gts_preconnect(&opt, &error);
  CHECK(rc == GTS_OK && error == NULL, "preconnect");
  if (error) printf("     error: %s\n", error);
  gts_string_free(error);
  error = NULL;
  rc = gts_recognize(pcm, (size_t)len, 0, &opt, NULL, NULL, &text, &error);
  CHECK(rc == GTS_OK && text && strcmp(text, EXPECTED) == 0, "transcript after preconnect");
  gts_string_free(text);
  gts_string_free(error);
  text = error = NULL;

  /* The whole result as JSON: text, confidence, segments with times. */
  rc = gts_recognize_details(pcm, (size_t)len, 0, &opt, NULL, NULL, &text, &error);
  CHECK(rc == GTS_OK && text && strstr(text, "{\"text\": \"and so my fellow Americans ask not") == text, "details: text first");
  CHECK(text && strstr(text, "\"confidence\": 0.") && strstr(text, "\"segments\": [{\"start_s\": 0.") &&
            strstr(text, "\"alternatives\": [{\"text\": \""),
        "details: confidence, segment times and other readings");
  if (text) printf("     %.150s...\n", text);
  gts_string_free(text);
  gts_string_free(error);
  text = error = NULL;
  CHECK(gts_recognize_details(pcm, (size_t)len, 0, &opt, NULL, NULL, NULL, &error) == GTS_ERR_ARGUMENT, "details: NULL json rejected");
  gts_string_free(error);
  error = NULL;
  {
    /* Settled words: read from inside the partial callback. */
    struct settle st = {0};
    st.session = gts_session_start(&opt, on_settle, &st, &error);
    CHECK(st.session != NULL && gts_session_settled_words(st.session) == 0, "settled words: 0 before any partial");
    CHECK(gts_session_settled_words(NULL) == -1, "settled words: NULL session");
    if (st.session) {
      for (long off = 0; off < len; off += 3200)
        gts_session_write(st.session, pcm + off, (size_t)(len - off < 3200 ? len - off : 3200), NULL);
      rc = gts_session_finish(st.session, &text, &error);
      CHECK(rc == GTS_OK && st.calls > 5 && st.max_settled >= 7 && st.more_than_words == 0 && st.open_tail > 0,
            "settled words: grow with the partials, never beyond them, tail left open");
      printf("     %d partials, up to %d settled words, %d with an open tail\n", st.calls, st.max_settled, st.open_tail);
      gts_string_free(text);
      gts_session_free(st.session);
    }
    gts_string_free(error);
    text = error = NULL;
  }
  {
    gts_session *d = gts_session_start(&opt, NULL, NULL, &error);
    CHECK(d != NULL, "details: session start");
    if (d) {
      CHECK(gts_session_write(d, pcm, (size_t)len, &error) == GTS_OK, "details: session write");
      rc = gts_session_finish_details(d, &text, &error);
      CHECK(rc == GTS_OK && text && strstr(text, "\"segments\": [{") && strstr(text, "for your country\""), "details: session finish");
      gts_string_free(text);
      gts_session_free(d);
    }
    gts_string_free(error);
    text = error = NULL;
  }
  gts_string_free(error);

  /* Streaming session with 100 ms writes. */
  memset(&seen, 0, sizeof seen);
  gts_session *s = gts_session_start(&opt, on_partial, &seen, &error);
  CHECK(s != NULL, "session start");
  for (long off = 0; s && off < len; off += 3200) {
    size_t n = (size_t)(len - off < 3200 ? len - off : 3200);
    if (gts_session_write(s, pcm + off, n, &error) != GTS_OK) { failures++; break; }
  }
  text = NULL;
  rc = gts_session_finish(s, &text, &error);
  CHECK(rc == GTS_OK && text && strcmp(text, EXPECTED) == 0, "session transcript");
  CHECK(seen.count > 5, "session partials");
  gts_string_free(text);
  rc = gts_session_finish(s, &text, &error);
  CHECK(rc == GTS_ERR_ARGUMENT && error != NULL, "second finish rejected");
  gts_string_free(error);
  gts_session_free(s);

  /* Deadline. */
  opt.timeout_seconds = 2;
  rc = gts_recognize(pcm, (size_t)len, 1, &opt, NULL, NULL, &text, &error);
  CHECK(rc == GTS_ERR_TIMEOUT && text == NULL && error != NULL, "deadline -> GTS_ERR_TIMEOUT");
  gts_string_free(error);

  /* Cancel a live session, then free. */
  opt.timeout_seconds = 60;
  s = gts_session_start(&opt, NULL, NULL, &error);
  gts_session_write(s, pcm, 32000, &error);
  gts_session_cancel(s);
  rc = gts_session_finish(s, &text, &error);
  CHECK(rc == GTS_ERR_CANCELLED, "cancel -> GTS_ERR_CANCELLED");
  gts_string_free(error);
  gts_session_free(s);

  /* Freeing a running session and NULL handling must be safe. */
  s = gts_session_start(&opt, NULL, NULL, NULL);
  gts_session_free(s);
  gts_session_free(NULL);
  gts_string_free(NULL);
  gts_session_cancel(NULL);
  CHECK(gts_session_write(NULL, pcm, 2, &error) == GTS_ERR_ARGUMENT, "NULL session rejected");
  gts_string_free(error);
  CHECK(gts_recognize(NULL, 10, 0, NULL, NULL, NULL, &text, &error) == GTS_ERR_ARGUMENT, "NULL pcm rejected");
  gts_string_free(error);
  CHECK(gts_recognize(pcm, 3, 0, NULL, NULL, NULL, &text, &error) == GTS_ERR_PROTOCOL, "odd PCM -> GTS_ERR_PROTOCOL");
  gts_string_free(error);
  opt.proxy = "socks5://nope";
  CHECK(gts_recognize(pcm, 2, 0, &opt, NULL, NULL, &text, &error) == GTS_ERR_PROXY, "bad proxy -> GTS_ERR_PROXY");
  gts_string_free(error);
  CHECK(gts_preconnect(&opt, &error) == GTS_ERR_PROXY && error != NULL, "preconnect with a bad proxy -> GTS_ERR_PROXY");
  gts_string_free(error);

  /* End-of-speech detection: keep feeding silence after the recording, as a
   * microphone would, until the library says the speaker has stopped. */
  opt = gts_options_default();
  opt.timeout_seconds = 60;
  s = gts_session_start(&opt, NULL, NULL, &error);
  CHECK(gts_session_detect_end_of_speech(s, 0.05) == GTS_ERR_ARGUMENT, "too short a quiet time rejected");
  CHECK(gts_session_detect_end_of_speech(s, 2.0) == GTS_OK, "end-of-speech detection enabled");
  {
    static uint8_t silence[3200];
    long off = 0;
    int chunks = 0, ended_at = -1;
    while (chunks < 600 && ended_at < 0) {
      const uint8_t *chunk = off < len ? pcm + off : silence;
      size_t n = off < len ? (size_t)(len - off < 3200 ? len - off : 3200) : sizeof silence;
      gts_session_write(s, chunk, n, NULL);
      off += 3200;
      chunks++;
      if (gts_session_speech_ended(s)) ended_at = chunks;
    }
    /* 110 chunks of speech, then two seconds (20 chunks) of quiet; the
       recording itself has a pause longer than one second. */
    CHECK(ended_at >= 115 && ended_at <= 135, "speech end detected two seconds after the recording");
  }
  text = NULL;
  rc = gts_session_finish(s, &text, &error);
  CHECK(rc == GTS_OK && text && strcmp(text, EXPECTED) == 0, "transcript after automatic stop");
  CHECK(gts_session_speech_ended(s) == 0 && gts_session_speech_ended(NULL) == 0, "finished or NULL session reports 0");
  gts_string_free(text);
  gts_string_free(error);
  gts_session_free(s);

  /* Locale and formatting. */
  opt = gts_options_default();
  opt.timeout_seconds = 60;
  opt.locale = "en_GB";
  text = NULL;
  rc = gts_recognize(pcm, (size_t)len, 0, &opt, NULL, NULL, &text, &error);
  CHECK(rc == GTS_OK && text && strstr(text, "for your country") != NULL, "locale en_GB accepted");
  gts_string_free(text);
  gts_string_free(error);

  /* Request profile: every key spelled out with the built-in values. */
  opt = gts_options_default();
  opt.timeout_seconds = 60;
  opt.profile =
      "# the built-in profile, written out\n"
      "locale = en_US\n"
      "client = voice-access\n"
      "os = Android\n"
      "device = E4810 dictation test\n"
      "model = E4810\n"
      "application = com.google.android.apps.accessibility.voiceaccess\n"
      "settings = 3:5 5:1 7:0 13:0 20:1 21:1\n"
      "up_path = /m/voice-search/up\n"
      "down_path = /m/voice-search/down\n";
  text = NULL;
  error = NULL;
  rc = gts_recognize(pcm, (size_t)len, 0, &opt, NULL, NULL, &text, &error);
  CHECK(rc == GTS_OK && text && strcmp(text, EXPECTED) == 0, "profile written out in full");
  gts_string_free(text);
  gts_string_free(error);
  /* The paths come from the profile: a wrong upload path must fail. */
  opt.profile = "up_path = /m/voice-search/no-such-path";
  text = NULL;
  error = NULL;
  rc = gts_recognize(pcm, (size_t)len, 0, &opt, NULL, NULL, &text, &error);
  printf("     wrong upload path: code %d, %s\n", rc, error ? error : "(no message)");
  CHECK(rc != GTS_OK && text == NULL, "profile paths are used");
  gts_string_free(text);
  gts_string_free(error);
  /* A wrong primary profile, then the real one as a fallback. */
  opt.profile = "up_path = /m/voice-search/no-such-path\n---\n";
  text = NULL;
  error = NULL;
  rc = gts_recognize(pcm, (size_t)len, 0, &opt, NULL, NULL, &text, &error);
  CHECK(rc == GTS_OK && text && strcmp(text, EXPECTED) == 0, "fallback profile used after a rejected one");
  if (rc != GTS_OK) printf("     fallback: code %d, %s\n", rc, error ? error : "(no message)");
  gts_string_free(text);
  gts_string_free(error);
  opt.profile = "colour = blue";
  text = NULL;
  error = NULL;
  rc = gts_recognize(pcm, (size_t)len, 0, &opt, NULL, NULL, &text, &error);
  CHECK(rc == GTS_ERR_ARGUMENT && error && strstr(error, "unknown key") != NULL, "invalid profile rejected");
  gts_string_free(error);
  error = NULL;
  CHECK(gts_session_start(&opt, NULL, NULL, &error) == NULL && error != NULL, "invalid profile rejected by session");
  gts_string_free(error);
  error = NULL;

  char *fmt = gts_format("hello i am here. is it ok", GTS_FORMAT_SENTENCES, 1);
  CHECK(fmt && strcmp(fmt, "Hello I am here. Is it ok") == 0, "format sentences");
  gts_string_free(fmt);
  fmt = gts_format("hello comma world period", GTS_FORMAT_COMMANDS, 1);
  CHECK(fmt && strcmp(fmt, "Hello, world.") == 0, "format commands");
  gts_string_free(fmt);
  fmt = gts_format("what time is it i think we should leave now", GTS_FORMAT_AUTO, 1);
  CHECK(fmt && strcmp(fmt, "What time is it? I think we should leave now.") == 0, "automatic punctuation");
  gts_string_free(fmt);
  fmt = gts_format("they was late and i have went home", GTS_FORMAT_AUTO_GRAMMAR, 1);
  CHECK(fmt && strcmp(fmt, "They were late and I have gone home.") == 0, "grammar correction");
  gts_string_free(fmt);
  fmt = gts_clean("So, you know, we we sold it.");
  CHECK(fmt && strcmp(fmt, "So, we sold it.") == 0, "cleanup");
  gts_string_free(fmt);
  CHECK(gts_clean(NULL) == NULL, "cleanup NULL");
  CHECK(gts_format(NULL, GTS_FORMAT_AUTO, 1) == NULL, "format NULL");

  /* Settling punctuation for partials: words arrive one at a time. */
  {
    const char *words[] = {"what", "time", "is", "it", "i", "think", "we", "should", "leave", "now"};
    char partial[256] = "";
    char *shown = NULL;
    int trailing_mark = 0;
    gts_live *live = gts_live_new();
    for (size_t i = 0; i < sizeof words / sizeof *words; i++) {
      if (i) strcat(partial, " ");
      strcat(partial, words[i]);
      gts_string_free(shown);
      shown = gts_live_partial(live, partial);
      size_t n = shown ? strlen(shown) : 0;
      if (n && strchr(".?,", shown[n - 1])) trailing_mark = 1;
    }
    CHECK(shown && strcmp(shown, "What time is it? I think we should leave now") == 0 && !trailing_mark,
          "live punctuation of partials");
    gts_string_free(shown);
    shown = gts_live_finish(live, partial);
    CHECK(shown && strcmp(shown, "What time is it? I think we should leave now.") == 0, "live punctuation final");
    gts_string_free(shown);
    CHECK(gts_live_partial(live, NULL) == NULL && gts_live_partial(NULL, "x") == NULL, "live punctuation NULL");
    /* A pause in the audio after "americans" puts a comma there. */
    static int16_t speech[16000];
    static uint8_t quiet[19200];
    for (size_t i = 0; i < sizeof speech / sizeof *speech; i++) speech[i] = (i / 20) % 2 ? 8000 : -8000;
    gts_string_free(gts_live_partial(live, "and so my fellow americans"));
    gts_live_audio(live, (const uint8_t *)speech, sizeof speech);
    gts_live_audio(live, quiet, sizeof quiet);
    gts_live_audio(live, (const uint8_t *)speech, 6400);
    shown = gts_live_finish(live, "and so my fellow americans ask not what your country can do for you ask what you can do for your country");
    CHECK(shown && (strstr(shown, "Americans, ask not") || strstr(shown, "Americans. Ask not")),
          "live punctuation puts a mark at a pause in the audio");
    if (shown) printf("     %s\n", shown);
    gts_string_free(shown);
    /* The same words without the audio: no mark there. */
    gts_string_free(gts_live_partial(live, "and so my fellow americans"));
    shown = gts_live_finish(live, "and so my fellow americans ask not what your country can do for you ask what you can do for your country");
    CHECK(shown && strstr(shown, "Americans ask not"), "no mark there without the pause");
    gts_string_free(shown);
    /* By position: all the audio is known before any words, as when a
     * recording is uploaded. The pause (1.0 to 1.6 s) goes after the last
     * word of the last partial that does not reach past it. */
    gts_live_audio(live, (const uint8_t *)speech, sizeof speech);
    gts_live_audio(live, quiet, sizeof quiet);
    gts_live_audio(live, (const uint8_t *)speech, 6400);
    gts_string_free(gts_live_partial_at(live, "and so my fellow americans", 0.9));
    gts_string_free(gts_live_partial_at(live, "and so my fellow americans ask not what your", 2.5));
    shown = gts_live_finish(live, "and so my fellow americans ask not what your country can do for you ask what you can do for your country");
    CHECK(shown && (strstr(shown, "Americans, ask not") || strstr(shown, "Americans. Ask not")), "pause placed by its position in the audio");
    gts_string_free(shown);
    gts_live_audio(live, (const uint8_t *)speech, sizeof speech);
    gts_live_audio(live, quiet, sizeof quiet);
    gts_live_audio(live, (const uint8_t *)speech, 6400);
    gts_string_free(gts_live_partial_at(live, "and so", 0.9));
    gts_string_free(gts_live_partial_at(live, "and so my fellow americans ask not what your", 2.5));
    shown = gts_live_finish(live, "and so my fellow americans ask not what your country can do for you ask what you can do for your country");
    CHECK(shown && strstr(shown, "Americans ask not"), "and not after words that came later in the audio");
    gts_string_free(shown);
    CHECK(gts_live_partial_at(NULL, "x", 1.0) == NULL && gts_session_audio_seconds(NULL) == -1.0, "position calls with NULL");

    /* Live: the whole recording written at once, its pauses still found. */
    {
      struct placed pl = {0};
      pl.live = live;
      gts_live_audio(live, pcm, (size_t)len);
      gts_options plain = gts_options_default();
      plain.timeout_seconds = 60;
      error = NULL;
      pl.session = gts_session_start(&plain, on_placed, &pl, &error);
      if (!pl.session && error) printf("     error: %s\n", error);
      CHECK(pl.session != NULL, "session for a recording with pauses");
      if (pl.session) {
        for (long off = 0; off < len; off += 32000)
          gts_session_write(pl.session, pcm + off, (size_t)(len - off < 32000 ? len - off : 32000), &error);
        text = NULL;
        rc = gts_session_finish(pl.session, &text, &error);
        shown = rc == GTS_OK && text ? gts_live_finish(live, text) : NULL;
        CHECK(shown && (strstr(shown, "Americans, ask not") || strstr(shown, "Americans. Ask not")),
              "recording sent at once keeps the mark its pause gives");
        CHECK(pl.last_seconds > 5.0 && pl.last_seconds < 12.0, "partials say how far into the audio they reach");
        if (shown) printf("     %s (reach up to %.2f s, %d partials placed)\n", shown, pl.last_seconds, pl.calls);
        gts_string_free(shown);
        gts_string_free(text);
        gts_session_free(pl.session);
      }
    }
    gts_live_audio(NULL, quiet, sizeof quiet);
    gts_live_audio(live, NULL, 4);
    gts_live_free(live);
    gts_live_free(NULL);
  }

  {
    char *italian = gts_format("i bambini e i genitori", GTS_FORMAT_SENTENCES_OTHER_LANGUAGE, 1);
    CHECK(italian && strcmp(italian, "I bambini e i genitori") == 0, "sentence capitals for another language leave its word i");
    gts_string_free(italian);
    char *turkish = gts_format("istanbul", GTS_FORMAT_SENTENCES_TURKISH, 1);
    CHECK(turkish && strcmp(turkish, "\xc4\xb0stanbul") == 0, "Turkish dotted capital");
    gts_string_free(turkish);
    char *english = gts_format("so i said", GTS_FORMAT_SENTENCES, 1);
    CHECK(english && strcmp(english, "So I said") == 0, "English pronoun");
    gts_string_free(english);
  }
  /* Another language from its model file (no network). */
  if (argc == 3) {
    FILE *mf = fopen(argv[2], "rb");
    static uint8_t model[4 << 20];
    size_t mlen = mf ? fread(model, 1, sizeof model, mf) : 0;
    if (mf) fclose(mf);
    CHECK(mlen > 1000, "Spanish punctuation model read");
    gts_live *es = gts_live_new_with_model(model, mlen, "es_ES");
    CHECK(es != NULL, "live punctuation from a model file");
    if (es) {
      const char *said = "d\xc3\xb3nde est\xc3\xa1 la estaci\xc3\xb3n de tren no lo s\xc3\xa9 creo que est\xc3\xa1 cerca del centro";
      gts_string_free(gts_live_partial(es, "d\xc3\xb3nde est\xc3\xa1 la estaci\xc3\xb3n"));
      char *shown = gts_live_finish(es, said);
      CHECK(shown && strstr(shown, "\xc2\xbf" "D\xc3\xb3nde est\xc3\xa1 la estaci\xc3\xb3n de tren?") == shown,
            "Spanish question with its opening mark");
      CHECK(shown && shown[strlen(shown) - 1] == '.', "Spanish text ends with a full stop");
      if (shown) printf("     %s\n", shown);
      gts_string_free(shown);
      gts_live_free(es);
    }
    CHECK(gts_live_new_with_model(model, 16, "es_ES") == NULL, "a cut-off model is refused");
    CHECK(gts_live_new_with_model((const uint8_t *)"not a model at all, only some text", 34, "es_ES") == NULL,
          "something that is not a model is refused");
    CHECK(gts_live_new_with_model(NULL, 0, "es_ES") == NULL, "NULL model is refused");
    gts_live *any = gts_live_new_with_model(model, mlen, NULL);
    CHECK(any != NULL, "a model without a locale is taken");
    gts_live_free(any);
  }

  free(pcm);
  printf("%s (%d failures)\n", failures ? "FAILED" : "ALL PASSED", failures);
  return failures ? 1 : 0;
}
