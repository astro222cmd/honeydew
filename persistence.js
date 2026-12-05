(() => {
  const DB_NAME = "HoneydewPersistenceDB";
  const DB_VERSION = 1;
  const STORE_FILES = "user_files";

  function openDB() {
    return new Promise((resolve, reject) => {
      const req = indexedDB.open(DB_NAME, DB_VERSION);
      req.onupgradeneeded = () => {
        const db = req.result;
        if (!db.objectStoreNames.contains(STORE_FILES)) {
          db.createObjectStore(STORE_FILES, { keyPath: "name" });
        }
      };
      req.onsuccess = () => resolve(req.result);
      req.onerror = () => reject(req.error);
    });
  }

  async function saveFile(name, blobOrData, mimeType = "text/plain") {
    const db = await openDB();
    const blob =
      blobOrData instanceof Blob
        ? blobOrData
        : new Blob([blobOrData], { type: mimeType });

    return new Promise((resolve, reject) => {
      const tx = db.transaction(STORE_FILES, "readwrite");
      tx.objectStore(STORE_FILES).put({
        name: name || `proyecto-${new Date().toISOString().slice(0, 19).replace(/[:T]/g, "-")}.txt`,
        type: blob.type || mimeType,
        size: blob.size,
        updatedAt: Date.now(),
        blob,
      });
      tx.oncomplete = () => {
        refreshPanel();
        resolve(true);
      };
      tx.onerror = () => reject(tx.error);
    });
  }

  async function listFiles() {
    const db = await openDB();
    return new Promise((resolve, reject) => {
      const tx = db.transaction(STORE_FILES, "readonly");
      const req = tx.objectStore(STORE_FILES).getAll();
      req.onsuccess = () =>
        resolve((req.result || []).sort((a, b) => b.updatedAt - a.updatedAt));
      req.onerror = () => reject(req.error);
    });
  }

  async function deleteFile(name) {
    const db = await openDB();
    return new Promise((resolve, reject) => {
      const tx = db.transaction(STORE_FILES, "readwrite");
      tx.objectStore(STORE_FILES).delete(name);
      tx.oncomplete = () => {
        refreshPanel();
        resolve(true);
      };
      tx.onerror = () => reject(tx.error);
    });
  }

  // Guarda cualquier Blob creado en memoria (captura el archivo cuando das Save)
  const blobRegistry = new Map();
  const origCreateObjectURL = URL.createObjectURL;
  URL.createObjectURL = function (obj) {
    const url = origCreateObjectURL.call(this, obj);
    if (obj instanceof Blob) {
      blobRegistry.set(url, obj);
    }
    return url;
  };

  // Intercepta descargas de <a> (tanto click() como clics reales)
  function captureAnchor(anchor) {
    if (!anchor || !anchor.href || !anchor.href.startsWith("blob:")) return;
    const fileName =
      anchor.download ||
      `honeydew-${new Date().toISOString().slice(0, 19).replace(/[:T]/g, "-")}.txt`;

    const cachedBlob = blobRegistry.get(anchor.href);
    if (cachedBlob) {
      saveFile(fileName, cachedBlob).catch(() => {});
      return;
    }

    fetch(anchor.href)
      .then((r) => r.blob())
      .then((blob) => saveFile(fileName, blob))
      .catch(() => {});
  }

  const origClick = HTMLAnchorElement.prototype.click;
  HTMLAnchorElement.prototype.click = function (...args) {
    try {
      captureAnchor(this);
    } catch (_) {}
    return origClick.apply(this, args);
  };

  document.addEventListener(
    "click",
    (e) => {
      const a = e.target && e.target.closest ? e.target.closest("a") : null;
      if (a) captureAnchor(a);
    },
    true
  );

  // Interfaz flotante minimalista para ver y recuperar proyectos guardados
  let listContainer = null;

  async function refreshPanel() {
    if (!listContainer) return;
    const files = await listFiles();
    if (!files.length) {
      listContainer.innerHTML =
        '<div style="opacity:.7;font-size:12px;">Aún no hay proyectos guardados aquí. Dale Save en Honeydew.</div>';
      return;
    }

    listContainer.innerHTML = "";
    files.forEach((f) => {
      const row = document.createElement("div");
      row.style.cssText =
        "display:flex;align-items:center;justify-content:space-between;gap:6px;padding:6px;border-bottom:1px solid #333;font-size:12px;";

      const info = document.createElement("div");
      info.style.cssText = "overflow:hidden;text-overflow:ellipsis;white-space:nowrap;flex:1;";
      const dateStr = new Date(f.updatedAt).toLocaleTimeString([], {
        hour: "2-digit",
        minute: "2-digit",
      });
      info.textContent = `${f.name} (${dateStr})`;

      const dlBtn = document.createElement("button");
      dlBtn.textContent = "Bajar";
      dlBtn.style.cssText =
        "background:#4caf50;color:#fff;border:none;border-radius:4px;padding:3px 7px;cursor:pointer;font-size:11px;";
      dlBtn.onclick = () => {
        const url = origCreateObjectURL.call(URL, f.blob);
        const a = document.createElement("a");
        a.href = url;
        a.download = f.name;
        document.body.appendChild(a);
        origClick.call(a);
        a.remove();
        setTimeout(() => URL.revokeObjectURL(url), 5000);
      };

      const delBtn = document.createElement("button");
      delBtn.textContent = "X";
      delBtn.style.cssText =
        "background:#c62828;color:#fff;border:none;border-radius:4px;padding:3px 6px;cursor:pointer;font-size:11px;";
      delBtn.onclick = () => deleteFile(f.name);

      row.append(info, dlBtn, delBtn);
      listContainer.appendChild(row);
    });
  }

  function mountUI() {
    if (document.getElementById("hd-persist-btn")) return;

    const btn = document.createElement("button");
    btn.id = "hd-persist-btn";
    btn.textContent = "Guardados";
    btn.style.cssText =
      "position:fixed;bottom:12px;right:12px;z-index:99999;background:#2b303b;color:#e6edf3;border:1px solid #444c56;border-radius:8px;padding:6px 10px;font:12px system-ui,sans-serif;cursor:pointer;opacity:0.85;";

    const panel = document.createElement("div");
    panel.style.cssText =
      "display:none;position:fixed;bottom:48px;right:12px;width:270px;max-height:260px;overflow-y:auto;z-index:99999;background:#1c2128;color:#e6edf3;border:1px solid #444c56;border-radius:10px;padding:10px;font:12px system-ui,sans-serif;box-shadow:0 8px 24px rgba(0,0,0,.45);";

    const title = document.createElement("div");
    title.textContent = "Proyectos en navegador (IndexedDB)";
    title.style.cssText = "font-weight:bold;margin-bottom:6px;font-size:12px;";

    listContainer = document.createElement("div");
    panel.append(title, listContainer);

    btn.onclick = () => {
      const open = panel.style.display === "block";
      panel.style.display = open ? "none" : "block";
      if (!open) refreshPanel();
    };

    document.body.append(btn, panel);
    refreshPanel();
  }

  if (document.readyState === "loading") {
    document.addEventListener("DOMContentLoaded", mountUI);
  } else {
    mountUI();
  }

  window.HoneydewPersistence = { saveFile, listFiles, deleteFile };
})();
