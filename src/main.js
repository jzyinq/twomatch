const { listen, emit } = window.__TAURI__.event;
const { writeText } = window.__TAURI__.clipboardManager;
const { getCurrentWindow } = window.__TAURI__.window;
const { invoke } = window.__TAURI__.core;

let dismissTimer = null;
let isHovering = false;

const dismissBar = document.getElementById("dismiss-bar");

function startDismissBar(durationMs) {
  dismissBar.style.transition = "none";
  dismissBar.style.width = "100%";
  dismissStartTime = Date.now();
  dismissDuration = durationMs;
  dismissRemaining = durationMs;
  requestAnimationFrame(() => {
    requestAnimationFrame(() => {
      dismissBar.style.transition = `width ${durationMs}ms linear`;
      dismissBar.style.width = "0";
    });
  });
}


function resetDismissBar() {
  dismissBar.style.transition = "none";
  dismissBar.style.width = "0";
}

function setLoading(targetLang) {
  const el = document.getElementById("translation-text");
  el.innerHTML = '<span class="loading-dots">Translating<span>.</span><span>.</span><span>.</span></span>';
  document.getElementById("tooltip").classList.remove("error");
  document.getElementById("copy-btn").disabled = true;
  document.getElementById("label").textContent = targetLang ? `?? → ${targetLang}` : "?? → ??";
  if (dismissTimer) {
    clearTimeout(dismissTimer);
    dismissTimer = null;
  }
  resetDismissBar();
}

function showTranslation({ text, auto_dismiss_seconds, error, detected_source_language, target_lang }) {
  console.log("[twomatch] Showing translation:", text);
  const el = document.getElementById("translation-text");
  el.textContent = text;
  document.getElementById("copy-btn").disabled = !!error;

  if (error) {
    document.getElementById("tooltip").classList.add("error");
    document.getElementById("label").textContent = "?? → ??";
  } else {
    document.getElementById("tooltip").classList.remove("error");
    const src = detected_source_language || "??";
    const tgt = target_lang || "??";
    document.getElementById("label").textContent = `${src} → ${tgt}`;
  }

  // Auto-dismiss (skip if mouse is hovering)
  if (dismissTimer) clearTimeout(dismissTimer);
  resetDismissBar();
  if (auto_dismiss_seconds > 0 && !isHovering) {
    const ms = auto_dismiss_seconds * 1000;
    dismissTimer = setTimeout(() => {
      getCurrentWindow().hide();
    }, ms);
    if (!error) {
      startDismissBar(ms);
    }
  }
}

// Listen for events from the backend (persistent listener)
listen("show-translation", (event) => {
  if (event.payload.loading) {
    setLoading(event.payload.target_lang);
  } else {
    showTranslation(event.payload);
  }
});

// Signal ready after listener is set up
emit("tooltip-ready");

// Pause auto-dismiss on hover
const tooltip = document.getElementById("tooltip");
tooltip.addEventListener("mouseenter", () => {
  isHovering = true;
  if (dismissTimer) {
    clearTimeout(dismissTimer);
    dismissTimer = null;
    resetDismissBar();
  }
});

// Resume auto-dismiss on mouse leave
tooltip.addEventListener("mouseleave", () => {
  isHovering = false;
  const resumeMs = 3000;
  dismissTimer = setTimeout(() => {
    getCurrentWindow().hide();
  }, resumeMs);
  startDismissBar(resumeMs);
});

// Close button
document.getElementById("close-btn").addEventListener("click", () => {
  getCurrentWindow().hide();
});

// Copy button
document.getElementById("copy-btn").addEventListener("click", async () => {
  const text = document.getElementById("translation-text").textContent;
  await writeText(text);
  const msg = document.getElementById("copied-msg");
  msg.style.display = "inline";
  setTimeout(() => {
    msg.style.display = "none";
  }, 1500);
});

// History button — open history window and hide tooltip
document.getElementById("history-btn").addEventListener("click", async () => {
  getCurrentWindow().hide();
  await invoke("open_history");
});
