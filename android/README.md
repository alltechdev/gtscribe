# Android packaging

Gradle project with two modules:

- `gtscribe` — Android library (AAR): the Java binding from
  `../bindings/java` (used in place, not copied) and `libgtscribe_jni.so` for
  arm64-v8a, armeabi-v7a and x86_64. minSdk 21. Declares `INTERNET`.
- `sample` — one-screen app in plain Java (no AndroidX, no Kotlin).
  **Start/Stop** streams the microphone (`AudioRecord`, 16 kHz mono 16-bit)
  into `Gtscribe.Session`, shows each partial in place of the previous one
  with punctuation that settles (`Gtscribe.LivePunctuation`), then the
  final text punctuated in full. The app opens the connections ahead of
  time (`Gtscribe.preconnect`) when it is shown and after each session, so
  Start sends audio at once. If the session fails
  after partials were shown, the last one stays on screen and the status
  says it is unconfirmed. **Test with built-in recording** runs
  `Gtscribe.recognize` on `tests/fixtures/public-jfk.pcm` (bundled as an
  asset at build time) and reports PASSED/FAILED, so a device can be
  checked without speaking. Both are plain focusable buttons, so a D-pad or
  keypad works. The self-test can also be started from a computer, and its
  result read from the log:

  ```bash
  adb shell am start -n dev.alltech.gtscribe.sample/.MainActivity --ez selftest true
  adb logcat -s gtscribe   # "Self-test PASSED in … ms: …" or FAILED / error
  ```

## Build

Needs: Rust with the Android targets, the NDK (r27c tested), the Android SDK
with `platforms;android-35` and `build-tools;35.0.0`, JDK 17 or 21 (Gradle
8.14 does not run on JDK 25), and Gradle 8.13 or newer (tested with 8.14.3;
Android Gradle Plugin 8.13.2).

```bash
# from the repository root
ANDROID_NDK_HOME=/path/to/ndk scripts/build-android.sh android/gtscribe/src/main

cd android
echo "sdk.dir=/path/to/android/sdk" > local.properties   # or export ANDROID_HOME
gradle :gtscribe:assembleRelease :sample:assembleDebug
```

Outputs:

- `gtscribe/build/outputs/aar/gtscribe-release.aar`
- `sample/build/outputs/apk/debug/sample-debug.apk`

The `platforms` workflow on GitHub builds the same two files and keeps
them for 30 days as the artifact `gtscribe-android` of each run (Actions →
the run → Artifacts). The APK holds the library for arm64, armv7 and
x86_64, so it installs on a phone as it is: `adb install sample-debug.apk`.

`src/main/jniLibs/` is a build product (ignored by git); the library build
stops with a clear message if any ABI is missing.

## Use the AAR in another app

Copy the AAR into the app's `libs/` and add
`implementation files('libs/gtscribe-release.aar')`. The AAR carries its
ProGuard/R8 keep rules. Do the work off the main thread:

```java
try (Gtscribe.Session s = new Gtscribe.Session(partial -> runOnUiThread(() -> view.setText(partial)))) {
    byte[] buf = new byte[3200];                  // 100 ms of 16 kHz mono 16-bit
    while (listening) {
        int n = audioRecord.read(buf, 0, buf.length);
        if (n > 0) s.write(buf, 0, n);
    }
    String text = Gtscribe.format(s.finish(), Gtscribe.FORMAT_AUTO, true);
    runOnUiThread(() -> view.setText(text));
}   // call s.cancel() from any thread (e.g. onDestroy) to abort
```

A recording made earlier goes to `Gtscribe.recognize(bytes, onPartial)` in
one call: raw 16 kHz mono 16-bit PCM, or the bytes of a WAV file of any
usual kind (any sample rate and channel count), which the library converts.

The app needs `RECORD_AUDIO` (runtime permission on Android 6+); `INTERNET`
comes from the library manifest. To punctuate partials, use one
`Gtscribe.LivePunctuation` per session (`partial(text)` for each partial,
`finish(text)` for the final text): `Gtscribe.format` is stateless, so
punctuating every partial with it would make marks appear and disappear.
Give it the microphone audio too (`audio(buf, 0, n)`) and the position of
each partial (`partial(text, session.audioSeconds())`): pauses in the speech
then place commas and sentence ends, whatever the network delay.

## What was verified

Built on Linux x86_64 on 2026-12-04 with NDK r27c, SDK platform 35,
build-tools 35.0.0, Gradle 8.14.3, AGP 8.13.2, JDK 21:

- `:gtscribe:assembleRelease` and `:sample:assembleDebug` build.
- The AAR contains `classes.jar` with the binding classes (no `LiveTest`),
  `jni/<abi>/libgtscribe_jni.so` for the three ABIs and the INTERNET
  permission.
- The APK contains `lib/<abi>/libgtscribe_jni.so` for the three ABIs and
  `assets/public-jfk.pcm`.

On the x86_64 API 30 emulator on GitHub Actions (runs 47406704189 and
47409778147): the app installs, loads the native library, and its
self-test recognizes the bundled recording live (`Self-test PASSED in
3875 ms` and `2026 ms`, exact transcript).

Not verified: nothing has been run on a phone. Microphone capture, the
permission flow, cancel on destroy, pre-connect and keypad navigation are
untested on a device. The release AAR is not minified
and the consumer keep rules have not been exercised by an R8 build of an app.
