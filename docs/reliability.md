# Reliability

What goes wrong in practice, found by running thousands of live sessions,
and what the library does about each. Counts are from 4 and 5 December
2026, from one machine behind an HTTP proxy, unless a GitHub run is named.

## Session dropped at startup

About 1 in 15 sessions that upload a whole file at full speed (24 of 366
with retry off) had `/up` closed by the far side within half a second,
before any response. Sessions sent back to back one at a time were not
affected (0 of 30), so it grows with concurrency.

**Handling:** nothing has been delivered at that point, so the client opens
a fresh session with a new pair and sends the audio again. With this on (the
default, `retries: 2`), 2,620 of 2,620 clips completed.

Measured again on 5 December on the same 300 clips, eight at a time, at
full speed: with retries off 11 of 300 were lost this way (each within
0.3 s, "connection closed before HTTP response" on `/up`); with the
default, 300 of 300 completed, 7 of them at the second attempt.
The same 300 clips at recording speed, eight at a time, retries off,
while the machine was also running the test suite: none lost, none
empty; and again with the default retries: none lost, none retried. The
drop at startup has only been seen on sessions that send their audio at
once. (All four runs: `evidence/librispeech-lost-sessions.jsonl`; the
word error rate was 5.66 % at full speed and at recording speed alike,
with the same 276 substitutions, 31 deletions and 17 insertions.)

**Cause: the development machine's proxy, not Google.** The same 300
clips, eight at a time at full speed, from a GitHub runner with a direct
connection (`.github/workflows/drops.yml`, run 47711650043): retries off,
0 of 300 lost; retries on, 0 of 300 lost and none retried; retries off
again, 0 of 300 lost. The first partial came after 0.18 s (median; 90th
percentile 0.23 to 0.24 s). The retry stays on by default: proxies of this
kind sit in front of many machines this runs on.

## No connection at all

A name lookup that fails, a refused connection, an unreachable network or
a connect timeout, as happens while a phone changes networks (and was seen
on an Android emulator whose network was not up yet).

**Handling:** nothing has been sent, so the session is started again after
a pause of 0.5 s, then 1 s (within `retries` and the deadline); the cause
is recorded in `Capture::retried_after` as `cannot connect to ...`.

## Real-time session that never starts

With the machine heavily loaded, 2 of 175 real-time sessions sent 21–25 s of
audio, received no partial at all, and ended with HTTP 500 on `/up`.

**Handling:**

- If `/down` has not answered within `down_ready_timeout` (5 s) of audio
  starting, or its connection is dropped, the session is restarted at once
  and the audio so far is replayed, so only a moment is lost.
- If the server answers 5xx at the end and nothing was delivered, the kept
  audio (up to 60 s) is replayed on a fresh session.

A third form was seen once, on a Windows runner (run 47434031105): `/down`
answered, so the session was not restarted, but it delivered nothing during
11 s of real-time audio; the complete result, with all its partials, then
came on `/up` when the audio ended. The text was right, only late. The
client cannot tell this from a speaker who has not said anything yet, so it
is left alone; an application that must show live text can watch for a
first partial and start over itself.

## What is never retried

- Anything after a partial result has reached the application: replaying
  could deliver the same words twice. The error is returned instead, and the
  application still has the last partial.
- HTTP 4xx, TLS and proxy errors, bad audio, cancellation, deadline. (An
  HTTP 4xx or a response that no longer parses does switch to the next
  fallback profile, if the application gave any; see
  [api-drift.md](api-drift.md).)
- More than `retries` times.

## Session that stalls after delivering partials

Seen once in 175 real-time sessions under load: partials arrived, then no
final result within the read timeout (18 s).

**Handling:** a live session now goes on in a new upstream session from
the audio that no result had covered (see "A connection lost in the
middle of a live session" and "Results that stop coming" below), so its
`finish` returns a result. Where that is not possible (one-shot
`recognize`, retries or continuation off, results that carried no
position, a second failure before any result) it stays an error:
replaying everything could deliver words twice, and the last partial is
never passed off as the final text. The application already holds that
partial (it was delivered through the callback) and should keep it on
screen marked as unconfirmed: the sample app and the relay test page do,
and the relay's error record carries it as `"partial"` (tested offline
with a fake service that stalls after one partial).

## Long recording sent faster than it was spoken

Seen in the EdAcc benchmark (6 sessions at once, full speed): all 8
recordings whose recognition needed more than 18 s failed with a read
timeout on `/up`, about 18 s after their upload ended, while partial
results were still arriving on `/down`. The service answers on `/up` only
once it has worked through all the audio, which it does at roughly four
times speaking speed; the client had stopped waiting too early.

**Handling:** while `/down` has delivered anything within the last
`read_timeout`, a read timeout on `/up` is not an error and the wait goes
on (the session deadline and cancel still apply). Once `/down` has been
quiet that long too, the timeout stands. Tested offline with a fake service
that sends partials for 1.3 s before answering on `/up`, with a 0.3 s read
timeout.

## Nothing said for longer than the read timeout

Seen on 6 December with Hebrew recordings sent at recording speed: 2 of
24 one-minute recordings failed with a read timeout on `/down`, 19 s
after the last partial result, in the middle of the upload. The service
had not gone away. It says nothing on `/down` while it hears nothing it
can write: through silence, and with the Hebrew model through whole
sentences (every one of those recordings has a stretch of 8 to 15 s
without a result). Tried in English with the test recording, 25 s of
silence, and the recording again, in one session: with the 18 s read
timeout it failed at 30 s; with a 60 s one the second half arrived as it
was spoken, 26 s after the last result of the first. A live session went
on in a new upstream session at that point, which it did not need.

**Handling:** while audio is still being sent, a read timeout on `/down`
is not an error; the timeout counts from the end of the upload (the
session deadline and cancel still apply, and a `/down` that is closed or
answers with an error is seen as before). A live session whose results
stand still while speech goes in is still replaced after `stalled_after`.
Checked live, one session each, no retries: 25 s and 60 s of silence
between two readings of the test recording, all 44 words both times,
nothing on `/down` for 26.2 s and 61.3 s; and the 24 Hebrew recordings
again, none failed, two of them through 19 and 21.6 s without a result.
Offline: a fake service that is
quiet for 1.2 s in the middle of a two-second paced upload, with a 0.3 s
read timeout (and the timeout still ends a session whose upload is over).
The body reader could not be read again after a timeout that fell
between the end of one chunk and the size of the next; that is fixed too.

## Last word lost when the audio stops right after it

Seen with one-word recordings (Speech Commands, 1,022 clips of one second):
60 % came back empty. With half a second of silence after the audio, 33 %
did; more silence, or silence before the word, changed nothing (see
[accuracy.md](accuracy.md)).

**Handling:** `trailing_silence` (default 0.5 s) is sent after the last
audio, before the end marker, all at once also in a session paced at
speaking speed. It costs about 0.04 s. Nothing is added when no audio was
sent.

## Words misheard in the browser when the microphone hears hiss

A browser delivers microphone audio at 44.1 or 48 kHz; the service takes
16 kHz. The browser client used to pick every third sample (with straight
lines between them), and then everything between 8 and 24 kHz, which
16 kHz audio cannot carry, shows up inside the speech band instead. With a
warbling 9 to 15 kHz sound added to the test microphone, real Chrome
transcribed the JFK recording as "And stole my fellow America ASK not
what your country..." and, on the fallback capture path, dropped "ask
not" altogether.

**Handling:** the client filters before it reduces the rate
(`makeResampler` in `gtscribe.js`, in the AudioWorklet and in the
fallback). The same recording with the same added sound now gives the
exact text on both paths. Files read by `gtscribe_core::Audio` get the
same treatment. How much this matters depends on the sound: on 40 minutes
of ordinary 32 kHz conversation, dropping samples without a filter gave
the same error rate as filtering ([accuracy.md](accuracy.md)); it is loud
sound above 8 kHz that does the damage.

## Long recordings

One speaker reading for 276 s (38 consecutive LibriSpeech utterances of
one chapter, joined), sent as a single recording at full speed (80 s):
4.3 % WER, against 4.4 % for the same utterances sent one by one. Nothing
is lost by sending a long recording in one piece.

Forty utterances by different speakers joined into 313 s lost four short
ones altogether ("took the papers sheet by sheet from the central table"
came back as "she table"), the same four at full speed, at speaking
speed and with 0.7 s of silence between the pieces; each is recognized
when sent on its own. The recognizer appears to settle on a voice: a
short remark by a new voice right after another speaker can go missing.
Audio spliced from different speakers is not what dictation looks like,
but a recording of several people talking is.

## A live session ends after five minutes

The service closes a session 300 seconds after it began, whatever is
happening in it: `/down` simply ends, without a final result. Seen twice
from the development machine (last partial result at 299.9 s both times)
and once from a GitHub runner on a direct connection (299.5 s; `long-session`
workflow, run 47478208415). A recording of the same 330 s sent at full
speed is unaffected: it is over in under a minute (all 30 repetitions of
the clip recognized, 54.5 s). Before this was handled, a dictation of
more than five minutes ended with an error and no text.

**Handling:** a live session (`StreamingSession`, and so the sessions of
the C, Java and .NET libraries, the relay and the command line's live
input) that is 240 s old goes on in a new upstream session at the next
pause (how long a pause: below), or 45 s later if the speaker never
pauses. The connections for it are opened a few seconds ahead. The
caller notices nothing: partial results keep the earlier text in front,
the counts of settled words and of audio covered go on from where they
were, the final result is the whole text, and its segments keep their
place in time. The audio before the pause goes to the old session, which
finishes by itself; the audio after it to the new one, with half a second
of silence in front (see below). If an earlier part fails after its words
were shown, they stay as last shown.

For the first 20 s after a session is due only a pause of 0.7 s or more
is taken, then any of a quarter of a second: a short pause is often in the
middle of a phrase.

`Options::continue_after` sets the age (`None` turns it off). One-shot
`recognize` is a single upstream session; at full speed the 330 s
recording took 54.5 s of it. How long a recording fits in one is not
measured.

The fourth 330 s run on the development machine (30 repetitions of the
JFK clip at recording speed, with everything described on this page) had
all 660 words (two of them heard differently: "watch" for "what"), no
partial result longer than the text, and never more than 2.2 s between
partial results. A GitHub runner's (`long-session` run 47556749240) had
the clip's last words 30 times. The runs before it are how the rest of
this page came about.

Twenty minutes the same way (the clip 110 times, with punctuation of
every partial result): exit 0, 2,420 of 2,420 words (five times "watch"
for "what"), five upstream sessions, never more than 2.2 s between partial
results, 9.2 MB at its peak.

**What a new session does with a beginning in mid-speech.** The first
330 s run that passed (30 repetitions of the JFK clip, real time, exit 0,
no partial result ever longer than the text) had 658 of 660 words: the
continuation fell at a quarter-second pause in "... what you can do for |
your country", and the new session left out "your country" (it was among
the other readings of its first segment). Sessions started at seven
points near the end of the clip, each followed by the whole clip, at
recording speed:

| Session begins at | Without silence in front | With 0.5 s of silence in front |
|---|---|---|
| 9.0 s | first nine words left out | complete |
| 9.3 s, 9.5 s | complete | not run |
| 9.6 s | first eight words left out | complete |
| 9.7 s, 9.8 s, 9.9 s | "your country" left out | complete (9.8 s; the others not run) |

One second of silence gave the same as half a second. So every upstream
session after the first is sent half a second of silence before its audio
(`Options::leading_silence` does the same for the first; positions and
times do not count it).

For whole utterances at full speed, silence in front changes nothing: 300
LibriSpeech test-clean utterances cut to begin exactly at the first speech
gave 6.10 % word errors as they were, 6.22 % with 0.25 s of silence in
front and 6.05 % with 0.5 s (44, 42 and 44 words deleted). So the first
session gets none by default.

The effect is not general either. 120 of those utterances with their first
40 % cut away, so that each begins in mid-sentence, at recording speed:
1289 words recognized without silence in front, 1288 with 0.5 s (10 clips
gained words, 11 lost some). The silence in front of later sessions rests
on the JFK recording alone; on this material it does neither good nor harm.
(Results of both measurements: `docs/evidence/librispeech-silence-in-front.jsonl`.)

**A new session that answers before it is on the books.** The new
upstream session was started a moment before the session noted that the
old one's text now belongs to an earlier part. A result of the new one
arriving in that moment was taken for the old part's text and shown in
its place, until the final result put both right. The real service takes
a tenth of a second or more to say anything, so this needs a stalled
machine; it showed as a test failing now and then on a loaded machine
(the fake service answers at once): 13 and 7 of 150 runs of that test
under load, none of 200 since the notes are made under the same lock that
every result takes, before the new session exists.

## A connection lost in the middle of a live session

Before results have begun, a lost session is started again with all its
audio (above). After that it could not be: the text shown would have come
twice. Now what was shown stays, and a new upstream session takes over
from the audio that no result had covered yet (the client keeps that
audio, at most 30 s of it). The caller's `write` and `finish` succeed.
Seen live once: `/down` reset by the peer 71 s into the second upstream
session of a 330 s run, which then ended with the error.

Tested live through a proxy on the same machine that closes both tunnels
5 s into the 11 s JFK recording, sent at recording speed (six runs, all
the same): "and so my fellow Americans ask not" had been shown; the
session went on and `finish` returned all 22 words, one of them heard
differently by the new session, which began at "what your country"
("watch your country"). Once `/down` has failed after results began, the
client stops sending audio into that session at the next piece, so the
caller's next `write` already goes to the new one.

The word at the join is the cost. The new session has not heard what
came before, and that changes what it hears: begun at 4.7, 4.9 or 5.1 s
of the recording (after "ask not"), a session returns "watch your country
can do for you" every time, with 0, 0.25, 0.5 or 1 s of silence in front
alike; the whole recording gives "what your country". Starting the new
session a few words earlier and leaving out the words heard twice would
need the two to be matched word for word, and a mismatch would put words
in twice; it is not done.

With retries or continuation turned off nothing is started again.

If the new session cannot be had either (no network for a moment, as
while a phone changes from one network to another), the session keeps
trying, twice a second, for `Options::reconnect_for` (20 s), and keeps the
audio written meanwhile, up to 30 s of it. After that it ends with the
error. Tested live through a proxy that cuts both tunnels and lets none
be opened for four seconds, 5 s into 22 s of speech (three runs, the
same each time): all 44 words in the result, one heard differently
where the new session began; eight attempts failed while the network was
away, and the ninth took over.

## The browser's connection to the relay is lost

The page talks to the relay over one WebSocket; when that drops, the
relay's session ends with it. The relay's partial records now say how far
into the audio they reach (`audio_seconds`), and both browser clients keep
the audio sent beyond that point (up to 30 s). When the socket closes
before a final result or an error record, the client opens a new one
(trying twice a second for 20 s), sends the kept audio and whatever comes
after, and shows the new session's text behind what was already shown; the
count of settled words and the audio position go on, and a sentence
capital the new session gives its first word in mid-sentence is taken
back. A session that closes again without a single result is replaced at
most five times in a row.

Tested in Chrome (live, four runs): every connection between page and
relay cut 5 s into the JFK recording; the page made one more connection,
text kept coming (14 or 15 further updates), what had been shown stayed,
and the final text had all 22 words, one of them heard differently where
the new session began. The logic by itself is tested in Node with
pretend sockets and clock: counts and positions across sessions, a loss
while finishing, no network for 19 s (goes on) and for more than 20 s
(gives up with what was shown), sessions that close without a word,
relay errors and cancel.

## Results that stop coming while the connections stay open

Seen once, in the third 330 s run: from 156 s on no result came for 86 s,
with no error on either connection and the audio still being taken. The
text of those 86 s was lost (489 of 660 words in the result); the session
went on only when it continued in a new upstream session at 242 s.

**Handling:** a live session watches for results arriving (any partial
result counts, with or without a position in the audio). When none has
come for ten seconds (`Options::stalled_after`) while speech, or anything
as loud, was written for at least half that time, a new upstream session takes over from the
audio not covered, as after a lost connection. The stalled one is left to
end by itself, and anything it still delivers is not used (its audio has
gone to the new one). Quiet audio never counts: nothing is expected to
come of it. A replacement that shows nothing either is replaced once
more, and then no more until results come: loud audio that is not speech
(music) costs two extra sessions, not one every ten seconds.
`finish` checks the same before it waits, so stopping a dictation whose
session has stalled does not wait for the stalled one.

Tested live through a local proxy that, 5 s into the JFK recording played
twice (22 s, recording speed), lets nothing more come back through the
open tunnels (four runs, all the same): the result had all 44 words (one
heard differently where the new session began), and the longest stretch without a partial result
was 13 s, the ten seconds and the time the new session needs to catch up
with ten seconds of audio.

## Cancel or deadline while a system call holds the session

A cancel or the deadline closes the session's sockets, which ends any read
or write blocked on them. On Windows a socket call was once seen not to
end (a cancel during `finish` returned after 4.5 s).

**Handling:** `StreamingSession::finish` (and `write` while the queue is
full) waits at most 0.5 s for the session thread after a cancel or the
deadline, then returns the cancel or timeout error without it; the thread
ends by itself later and delivers nothing more. Tested offline with a
session thread held in a slow callback.

## Speech that gets quieter during a session

Found on 6 December while joining recordings into long dictations: the
service follows the loudest speech of a session and leaves out much of
what is said far below it, as if it were someone in the background.

106 recordings of six FLEURS sentences in a row, each sentence from
another speaker and at the level it was recorded at (they differ by up
to 40 dB), keep 78 % of the words that the same sentences get when each
is recognized alone. Which sentences lose their words:

| Level against the sentence before | Sentences | Words kept |
|---|---|---|
| 12 dB or more below | 124 | 37.7 % |
| 6 to 12 dB below | 40 | 76.3 % |
| 2 to 6 dB below | 53 | 91.0 % |
| 12 dB or more above | 131 | 94.1 % |

The first sentence of a recording never loses any. With every sentence
brought to one level before joining, 94 % of the words are kept; six
different LibriSpeech readers in a row, who are at much the same level,
keep 96.5 %, and six utterances of one reader 99.9 %. So it is mostly the
level, and a little the change of voice.

One reader, the level alone changed (30 recordings of six consecutive
LibriSpeech utterances, the last three turned down):

| Words kept | First half | Second half |
|---|---|---|
| As recorded | 99.5 % | 98.4 % |
| Second half 10 dB down | 99.5 % | 98.1 % |
| Second half 20 dB down | 99.4 % | **85.2 %** |
| 20 dB down, through the leveller | 99.1 % | **97.7 %** |
| 10 dB down, through the leveller | 99.1 % | 98.3 % |

A fall of 10 dB (leaning back from the microphone) costs nothing; 20 dB
(across the room, or a second person further away) costs one word in
seven.

**Handling:** `gtscribe_core::Leveler` raises speech that has fallen more
than 6 dB below the loudest so far to 6 dB below it, before the audio is
sent. It takes the loudest 20 ms of the last 0.8 s of speech as the level
now, raises the gain over a tenth of a second and takes it back within
milliseconds when the speaker is loud again; it never turns anything
down, does not move while nobody speaks, and adds no delay. Audio at a
steady level passes through sample for sample (unit tests). On the 2,017
single LibriSpeech utterances it changes 1,385 (a voice falls 8 dB within
an ordinary utterance, in the median), and their word error rate stays at
6.40 %; 72 texts differ, 28 for the better and 29 for the worse.

It is **off unless asked for**: what it raises is whatever speech is far
below the loudest, and in a noisy place that is other people talking
while the speaker is silent, which the service leaves out in part. Measured with another reader's
utterance, 25 dB down, put between three utterances of a speaker (30
recordings): the service writes 59 % of the other voice's words as it
is, and 76 % through the leveller; the speaker's own words stay (98.6
and 97.6 %). (A voice between utterances, not one talking over the
speaker, which the leveller does not raise: the level it follows is then
the speaker's.) Switch it on for one microphone and several speakers, or a
speaker who moves: `Options::steady_level`, `steady_level = on` in a
profile (which reaches C, Java and .NET), `--steady-level` in the CLI
and on the relay. Checked live through the CLI on a recording with the
20 dB fall: 192 of 194 words with the flag, with the profile key and as
live input on stdin, and through the relay started with the flag, 181
without; on another, at speaking speed with
punctuation, 97 words against 91 (the reference has 96).

The FLEURS recordings from the top keep 89 % of their words through the
leveller instead of 79 % (94 % when levelled by hand): their falls of up
to 40 dB are more than the 30 dB it will raise, and the first second
after a fall is over before it has acted.

Hebrew, 6 December: a third of the Hebrew FLEURS recordings are very
quiet (their loud parts near −59 dBFS, against −13 for the median one),
so the 24 long recordings made by joining six of them have falls of 47
dB in the median. Recognized live at recording speed, they lose 912 of
their 2,424 words as they are (word error rate 48.5 %) and 576 through
the leveller (37.5 %). The quiet recordings do worse on their own as
well (35.9 % against 25.4 %), but not for being quiet: raised by hand to
a normal level they come out at 33.7 % against 35.5 %.

Reproduce: `cargo run --release -p gtscribe-core --example level -- in.pcm
out.pcm` applies the leveller to a file; `gtscribe bench` and a count of
the words do the rest.

## Knobs

| Option | Default | Meaning |
|---|---|---|
| `retries` | 2 | Fresh sessions allowed when nothing was delivered; 0 disables |
| `down_ready_timeout` | 5 s | How long `/down` may stay silent once audio flows |
| `timeout` | none | Deadline for the whole session |
| `fallback_profiles` | none | Request profiles tried in order when the service rejects the one before |
| `read_timeout` | 18 s | Longest silence on a connection once the audio is sent (on `/up`: on both connections); while audio is being sent `/down` may stay quiet |
| `trailing_silence` | 0.5 s | Silence sent after the last audio; 0 disables |
| `leading_silence` | none | Silence sent before the first audio (every later upstream session of a live session gets 0.5 s regardless) |
| `reconnect_for` | 20 s | How long a live session keeps trying when its connections are lost and none can be opened; zero gives up at once |
| `stalled_after` | 10 s | A live session's upstream session whose results stand still this long while speech is sent is replaced; none disables |
| `continue_after` | 240 s | Age at which a live session goes on in a new upstream session at the next pause; none disables |
| `steady_level` | off | Raise speech that falls more than 6 dB below the loudest so far before it is sent (above); also `steady_level = on` in a profile |

`Capture::attempts` counts the sessions started for one recognition and
`Capture::retried_after` says why each earlier one was given up (failure
class and message). `gtscribe bench` writes both into every result line
(`attempts`, `retried_after`, and `class` for a failure), and
`scripts/bench-summary.sh results.jsonl` counts failures by class, retries
by cause and the time to first partial. `Capture::audio_started` is when
the first audio frame was sent (bench: `audio_start_s`), and
`bench --partials` adds every partial result with its arrival time
(`partial_times`), which lines partials up with the audio.

Every failure carries a class (`Error::drift_class`) that separates network
trouble from a change in the service; see [api-drift.md](api-drift.md).
