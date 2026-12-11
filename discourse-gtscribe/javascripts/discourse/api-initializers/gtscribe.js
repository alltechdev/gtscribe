import { apiInitializer } from "discourse/lib/api";
import I18n, { i18n } from "discourse-i18n";
import GtscribeEditorMic from "../components/gtscribe-editor-mic";
import { MicrophoneError, RelayError, startDictation } from "../lib/gtscribe-client";
import state from "../lib/gtscribe-state";

// Characters that Markdown would read as formatting, escaped so that dictated
// text stays as spoken; and the starts of lists, headings and quotes.
function escapeMarkdown(text) {
  return text
    .replace(/[\\`*_[\]<>#|~&]/g, "\\$&")
    .replace(/^(\d+)([.)])/, "$1\\$2")
    .replace(/^([-+=])/, "\\$1");
}

// The speech locale for a Discourse interface language: the language with
// the region its speakers most often have, or the interface's own region.
const SPEECH_LOCALES = {
  ar: "ar_EG", bg: "bg_BG", ca: "ca_ES", cs: "cs_CZ", da: "da_DK", de: "de_DE",
  el: "el_GR", en: "en_US", en_GB: "en_GB", es: "es_ES", et: "et_EE", fa_IR: "fa_IR",
  fi: "fi_FI", fr: "fr_FR", gl: "gl_ES", he: "he_IL", hr: "hr_HR", hu: "hu_HU",
  hy: "hy_AM", id: "id_ID", it: "it_IT", ja: "ja_JP", ko: "ko_KR", lt: "lt_LT",
  lv: "lv_LV", nb_NO: "nb_NO", nl: "nl_NL", pl_PL: "pl_PL", pt: "pt_PT",
  pt_BR: "pt_BR", ro: "ro_RO", ru: "ru_RU", sk: "sk_SK", sl: "sl_SI", sr: "sr_RS",
  sv: "sv_SE", sw: "sw_KE", te: "te_IN", th: "th_TH", tr_TR: "tr_TR", uk: "uk_UA",
  ur: "ur_PK", vi: "vi_VN", zh_CN: "cmn_Hans_CN", zh_TW: "cmn_Hant_TW",
};

// The language to recognize: the component's locale setting when set,
// otherwise the reader's own interface language.
function speechLocale() {
  const fixed = settings.locale?.trim();
  if (fixed) {
    return fixed;
  }
  const ui = I18n.currentLocale?.() || "";
  return SPEECH_LOCALES[ui] || SPEECH_LOCALES[ui.split(/[_-]/)[0]] || undefined;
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
    state.listening = on;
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

  state.icon = settings.button_icon?.trim() || "microphone-lines";
  state.available = true;
  api.renderInOutlet("after-d-editor", GtscribeEditorMic);

  api.onToolbarCreate((toolbar) => {
    toolbar.addButton({
      id: "gtscribe-dictate",
      // Hidden: the button in the editor's corner presses it.
      group: "fontStyles",
      unshift: true,
      icon: state.icon,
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
          const dictation = await startDictation({
            url,
            onPartial: replace,
            locale: speechLocale(),
            clean: settings.clean,
          });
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
    state.listening = false;
  });
});
