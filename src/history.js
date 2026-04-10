const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;

const historyList = document.getElementById("history-list");
const emptyState = document.getElementById("empty-state");
const clearBtn = document.getElementById("clear-btn");

async function loadHistory() {
  try {
    const entries = await invoke("get_history");
    renderHistory(entries);
  } catch (e) {
    console.error("[twomatch] Failed to load history:", e);
    historyList.innerHTML = "";
    emptyState.textContent = "Failed to load history";
    emptyState.style.display = "block";
  }
}

function renderHistory(entries) {
  historyList.innerHTML = "";

  if (entries.length === 0) {
    emptyState.style.display = "block";
    clearBtn.disabled = true;
    return;
  }

  emptyState.style.display = "none";
  clearBtn.disabled = false;

  for (const entry of entries) {
    const item = document.createElement("div");
    item.className = "history-item";

    const source = document.createElement("div");
    source.className = "source-text";
    source.textContent = entry.source_text;

    const arrow = document.createElement("div");
    arrow.className = "arrow-row";
    arrow.textContent = entry.source_lang + " \u2192 " + entry.target_lang;

    const translated = document.createElement("div");
    translated.className = "translated-text";
    translated.textContent = entry.translated_text;

    const time = document.createElement("div");
    time.className = "timestamp";
    time.textContent = formatTimestamp(entry.created_at);

    item.appendChild(source);
    item.appendChild(arrow);
    item.appendChild(translated);
    item.appendChild(time);
    historyList.appendChild(item);
  }
}

function formatTimestamp(ts) {
  // ts comes as "YYYY-MM-DD HH:MM:SS" in UTC from SQLite
  try {
    const date = new Date(ts + "Z");
    return date.toLocaleString();
  } catch {
    return ts;
  }
}

clearBtn.addEventListener("click", async () => {
  try {
    await invoke("clear_history");
    renderHistory([]);
  } catch (e) {
    console.error("[twomatch] Failed to clear history:", e);
  }
});

// Auto-refresh when a new translation is saved
listen("history-updated", () => {
  loadHistory();
});

// Initial load
loadHistory();
