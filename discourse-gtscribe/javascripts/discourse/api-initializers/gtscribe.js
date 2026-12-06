import { apiInitializer } from "discourse/lib/api";
import { i18n } from "discourse-i18n";
import { MicrophoneError, RelayError, startDictation } from "../lib/gtscribe-client";

// Characters that Markdown would read as formatting, escaped so that dictated
// text stays as spoken; and the starts of lists, headings and quotes.
function escapeMarkdown(text) {
  return text
    .replace(/[\\`*_[\]<>#|~&]/g, "\\$&")
    .replace(/^(\d+)([.)])/, "$1\\$2")
    .replace(/^([-+=])/, "\\$1");
}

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

  // Writes the dictated text where the cursor was when the button was
  // pressed, replacing the previous hypothesis each time. Returns null when
  // there is no editor to write into.
  function draftWriter(toolbarEvent) {
    const editor = document.querySelector(".d-editor-input");
    if (editor instanceof HTMLTextAreaElement) {
      // The Markdown editor: the draft occupies [start, start + length).
      const start = editor.selectionStart;
      const needsSpace = start > 0 && !/\s/.test(editor.value[start - 1]);
      let length = editor.selectionEnd - start;
      return (text) => {
        const value = (needsSpace && text ? " " : "") + text;
        editor.setRangeText(value, start, start + length, "end");
        length = value.length;
        editor.dispatchEvent(new Event("input", { bubbles: true }));
      };
    }

    // The rich editor takes Markdown through the toolbar event, at the
    // selection the event captured: move that selection over the draft before
    // each write. The text is escaped so that it stays plain text, and a
    // leading space is written as an entity, which Markdown does not trim.
    const selected = toolbarEvent?.selected;
    if (!selected || typeof toolbarEvent.addText !== "function") {
      return null;
    }
    const start = selected.start;
    const needsSpace = /\S$/.test(selected.pre || "");
    let length = selected.end - start;
    return (text) => {
      if (!text) {
        return;
      }
      selected.start = start;
      selected.end = start + length;
      toolbarEvent.addText((needsSpace ? "&#32;" : "") + escapeMarkdown(text));
      length = (needsSpace ? 1 : 0) + text.length;
    };
  }

  api.onToolbarCreate((toolbar) => {
    toolbar.addButton({
      id: "gtscribe-dictate",
      group: "extras",
      icon: settings.button_icon?.trim() || "microphone-lines",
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

        const replace = draftWriter(toolbarEvent);
        if (!replace) {
          return;
        }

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
