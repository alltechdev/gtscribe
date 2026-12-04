import { apiInitializer } from "discourse/lib/api";
import { i18n } from "discourse-i18n";
import { MicrophoneError, RelayError, startDictation } from "../lib/gtscribe-client";

// Adds a dictation button to the composer toolbar. While listening, the
// current hypothesis replaces the previous one at the cursor; pressing the
// button again keeps the final text.
export default apiInitializer((api) => {
  const url = settings.relay_url?.trim();
  if (!url) {
    return;
  }
  const user = api.getCurrentUser();
  if (!user) {
    return;
  }
  const groups = (settings.allowed_groups || "").split("|").filter(Boolean).map(Number);
  if (groups.length && !user.groups?.some((group) => groups.includes(group.id))) {
    return;
  }

  let session = null;

  function showError(error) {
    let message;
    if (error instanceof MicrophoneError) {
      message = i18n(themePrefix("gtscribe.error_microphone"));
    } else if (error instanceof RelayError) {
      message = i18n(themePrefix("gtscribe.error_relay"));
    } else {
      message = i18n(themePrefix("gtscribe.error_generic"), { message: error.message });
    }
    api.container.lookup("service:dialog").alert(message);
  }

  function setListening(on) {
    const button = document.querySelector(".d-editor-button-bar .gtscribe-button");
    button?.classList.toggle("gtscribe-listening", on);
    button?.setAttribute("aria-pressed", String(on));
    button?.setAttribute("title", i18n(themePrefix(on ? "gtscribe.stop" : "gtscribe.start")));
  }

  api.onToolbarCreate((toolbar) => {
    toolbar.addButton({
      id: "gtscribe-dictate",
      group: "extras",
      icon: "microphone",
      className: "gtscribe-button",
      title: themePrefix("gtscribe.start"),
      perform: async (toolbarEvent) => {
        if (session) {
          const current = session;
          session = null;
          setListening(false);
          try {
            current.commit(await current.dictation.finish());
          } catch (error) {
            showError(error);
          }
          return;
        }

        const textarea = document.querySelector(".d-editor-input");
        if (!textarea) {
          return;
        }
        // The draft occupies [start, start + length) and is replaced by
        // each new hypothesis.
        const start = textarea.selectionStart;
        const needsSpace = start > 0 && !/\s/.test(textarea.value[start - 1]);
        let length = textarea.selectionEnd - start;
        const replace = (text) => {
          const value = (needsSpace && text ? " " : "") + text;
          textarea.setRangeText(value, start, start + length, "end");
          length = value.length;
          textarea.dispatchEvent(new Event("input", { bubbles: true }));
        };

        try {
          const dictation = await startDictation({ url, onPartial: replace, locale: settings.locale?.trim() || undefined });
          session = { dictation, commit: replace };
          setListening(true);
        } catch (error) {
          showError(error);
        }
      },
    });
  });

  // Leaving the composer abandons a running dictation.
  api.onAppEvent("composer:closed", () => {
    session?.dictation.cancel();
    session = null;
  });
});
