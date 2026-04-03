const { listen, emit } = window.__TAURI__.event;
const { writeText } = window.__TAURI__.clipboardManager;
const { getCurrentWindow } = window.__TAURI__.window;

let dismissTimer = null;
let isHovering = false;

function setLoading() {
  const el = document.getElementById("translation-text");
  el.innerHTML = '<span class="loading-dots">Translating<span>.</span><span>.</span><span>.</span></span>';
  document.getElementById("tooltip").classList.remove("error");
  document.getElementById("copy-btn").disabled = true;
  if (dismissTimer) {
    clearTimeout(dismissTimer);
    dismissTimer = null;
  }
}

function showTranslation({ text, auto_dismiss_seconds, error }) {
  console.log("[clip-translate] Showing translation:", text);
  const el = document.getElementById("translation-text");
  el.textContent = text;
  document.getElementById("copy-btn").disabled = !!error;

  if (error) {
    document.getElementById("tooltip").classList.add("error");
  } else {
    document.getElementById("tooltip").classList.remove("error");
  }

  // Auto-dismiss (skip if mouse is hovering)
  if (dismissTimer) clearTimeout(dismissTimer);
  if (auto_dismiss_seconds > 0 && !isHovering) {
    dismissTimer = setTimeout(() => {
      getCurrentWindow().hide();
    }, auto_dismiss_seconds * 1000);
  }
}

// Listen for events from the backend (persistent listener)
listen("show-translation", (event) => {
  if (event.payload.loading) {
    setLoading();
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
  }
});

// Resume auto-dismiss on mouse leave
tooltip.addEventListener("mouseleave", () => {
  isHovering = false;
  dismissTimer = setTimeout(() => {
    getCurrentWindow().hide();
  }, 3000);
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
