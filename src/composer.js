const { invoke } = window.__TAURI__.core;

const SUPPORTED_TARGET_LANGUAGES = new Set(["PL", "EN", "UK"]);

const composer = document.getElementById("composer");
const sourceText = document.getElementById("source-text");
const targetLang = document.getElementById("target-lang");
const statusText = document.getElementById("status-text");
const translationOutput = document.getElementById("translation-output");
const languagePair = document.getElementById("language-pair");

let debounceTimer = null;
let requestRevision = 0;
let isConfigReady = false;

function nextRevision() {
  requestRevision += 1;
  return requestRevision;
}

function setState(state, message, translation, pair = "") {
  composer.dataset.state = state;
  statusText.textContent = message;
  translationOutput.textContent = translation;
  languagePair.textContent = pair;
}

function setStatus(state, message) {
  composer.dataset.state = state;
  statusText.textContent = message;
}

function renderIdle() {
  setState("idle", "Type or paste text to translate.", "Translation will appear here.");
}

function renderLoading() {
  setStatus("loading", "Translating...");
}

function renderPending() {
  setStatus("pending", "Waiting for typing to stop...");
}

function renderSuccess(result, target) {
  const source = result.detected_source_language || "??";
  setState(
    "success",
    "Translation ready.",
    result.text,
    `${source} -> ${target}`
  );
}

function renderError(error) {
  const message = typeof error === "string" ? error : String(error);
  setState("error", "Translation failed.", message);
}

async function translateNow(revision) {
  if (revision !== requestRevision) {
    return;
  }

  const text = sourceText.value.trim();
  const target = targetLang.value;

  if (!text) {
    renderIdle();
    return;
  }

  renderLoading();

  try {
    const result = await invoke("translate_manual_text", {
      request: {
        text,
        target_lang: target,
      },
    });

    if (revision !== requestRevision) {
      return;
    }

    renderSuccess(result, target);

    invoke("save_manual_translation", {
      request: {
        source_text: text,
        translated_text: result.text,
        target_lang: target,
        detected_source_language: result.detected_source_language,
      },
    }).catch((error) => {
      console.error("[twomatch] Failed to save manual translation:", error);
    });
  } catch (error) {
    if (revision !== requestRevision) {
      return;
    }

    renderError(error);
  }
}

function scheduleTranslation() {
  if (!isConfigReady) {
    return;
  }

  window.clearTimeout(debounceTimer);

  const revision = nextRevision();

  if (!sourceText.value.trim()) {
    renderIdle();
    return;
  }

  renderPending();

  debounceTimer = window.setTimeout(() => {
    translateNow(revision);
  }, 500);
}

function retranslateImmediately() {
  if (!isConfigReady) {
    return;
  }

  window.clearTimeout(debounceTimer);

  const revision = nextRevision();

  if (!sourceText.value.trim()) {
    renderIdle();
    return;
  }

  translateNow(revision);
}

async function loadConfig() {
  try {
    const config = await invoke("get_config");
    const configTarget = (config.target_lang || "").trim().toUpperCase();

    if (SUPPORTED_TARGET_LANGUAGES.has(configTarget)) {
      targetLang.value = configTarget;
    }
  } catch (error) {
    console.error("[twomatch] Failed to load config:", error);
  } finally {
    isConfigReady = true;
    sourceText.disabled = false;
    targetLang.disabled = false;

    if (sourceText.value.trim()) {
      scheduleTranslation();
    } else {
      renderIdle();
    }

    sourceText.focus();
  }
}

sourceText.addEventListener("input", scheduleTranslation);
targetLang.addEventListener("change", retranslateImmediately);

loadConfig();
