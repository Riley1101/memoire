// The app's disk, kept in IndexedDB: one record per folder or file, keyed
// by its path. `bytes` is null for a folder; `modified` is milliseconds
// since 1970. Read whole when the app starts, written as it changes.

const NAME = "memoire";
const STORE = "disk";

let opened;

function open() {
  opened ??= new Promise((resolve, reject) => {
    const request = indexedDB.open(NAME, 1);
    request.onupgradeneeded = () => request.result.createObjectStore(STORE);
    request.onsuccess = () => resolve(request.result);
    request.onerror = () => reject(request.error);
  });
  return opened;
}

function done(transaction) {
  return new Promise((resolve, reject) => {
    transaction.oncomplete = () => resolve();
    transaction.onerror = () => reject(transaction.error);
    transaction.onabort = () => reject(transaction.error ?? new Error("The save was stopped."));
  });
}

/**
 * Whether this tab may have the library. Each tab keeps a copy in memory and
 * writes whole files back, so two would write over each other's: the first
 * tab holds a lock until it closes, and a second is turned away. A browser
 * without Web Locks has to be trusted to have one tab.
 */
export function claimDisk() {
  if (!navigator.locks) return Promise.resolve(true);
  return new Promise((resolve) =>
    navigator.locks.request(NAME, { ifAvailable: true }, (lock) => {
      resolve(lock !== null);
      // Held for as long as the page lives.
      return lock && new Promise(() => {});
    }),
  );
}

/** Every folder and file: `[{ path, bytes, modified }]`. */
export async function loadDisk() {
  // Ask the browser not to clear the library to make room for other sites.
  navigator.storage?.persist?.().catch(() => {});
  const db = await open();
  const transaction = db.transaction(STORE, "readonly");
  const store = transaction.objectStore(STORE);
  const [keys, values] = await Promise.all(
    [store.getAllKeys(), store.getAll()].map(
      (request) =>
        new Promise((resolve, reject) => {
          request.onsuccess = () => resolve(request.result);
          request.onerror = () => reject(request.error);
        }),
    ),
  );
  return keys.map((path, i) => ({ path, bytes: values[i].bytes, modified: values[i].modified }));
}

/** Writes `[{ path, bytes, modified }]`, deleting each whose `deleted` is set, in one transaction. */
export async function saveDisk(changes) {
  const db = await open();
  const transaction = db.transaction(STORE, "readwrite");
  const store = transaction.objectStore(STORE);
  for (const change of changes) {
    if (change.deleted) store.delete(change.path);
    else store.put({ bytes: change.bytes, modified: change.modified }, change.path);
  }
  await done(transaction);
}
