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

  async function saveFile(name, blobOrData, mimeType = "application/octet-stream") {
    const db = await openDB();
    const blob =
      blobOrData instanceof Blob
        ? blobOrData
        : new Blob([blobOrData], { type: mimeType });

    return new Promise((resolve, reject) => {
      const tx = db.transaction(STORE_FILES, "readwrite");
      tx.objectStore(STORE_FILES).put({
        name,
        type: blob.type || mimeType,
        size: blob.size,
        updatedAt: Date.now(),
        blob,
      });
      tx.oncomplete = () => resolve(true);
      tx.onerror = () => reject(tx.error);
    });
  }

  async function listFiles() {
    const db = await openDB();
    return new Promise((resolve, reject) => {
      const tx = db.transaction(STORE_FILES, "readonly");
      const req = tx.objectStore(STORE_FILES).getAll();
      req.onsuccess = () =>
        resolve(
          (req.result || []).map(({ name, type, size, updatedAt }) => ({
            name,
            type,
            size,
            updatedAt,
          }))
        );
      req.onerror = () => reject(req.error);
    });
  }

  async function getFileBlob(name) {
    const db = await openDB();
    return new Promise((resolve, reject) => {
      const tx = db.transaction(STORE_FILES, "readonly");
      const req = tx.objectStore(STORE_FILES).get(name);
      req.onsuccess = () => resolve(req.result ? req.result.blob : null);
      req.onerror = () => reject(req.error);
    });
  }

  // Guarda automáticamente cualquier archivo que la app intente descargar
  const origClick = HTMLAnchorElement.prototype.click;
  HTMLAnchorElement.prototype.click = function (...args) {
    try {
      if (this.download && this.href && this.href.startsWith("blob:")) {
        fetch(this.href)
          .then((r) => r.blob())
          .then((blob) => saveFile(this.download, blob))
          .catch(() => {});
      }
    } catch (_) {}
    return origClick.apply(this, args);
  };

  window.HoneydewPersistence = {
    saveFile,
    listFiles,
    getFileBlob,
  };
})();
