import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import { toast } from '$lib/toast.js';
import { codexChat } from '$lib/runes/codex.svelte.js';
import { memoryManager } from '$lib/runes/memory.svelte.js';

/**
 * LLM events
 * @type {Record<string, string>}
 *
 * This enum map directly to ChatEvent enum in Rust backend
 * @see src-tauri/workers.rs
 */
const LLM_EVENTS = {
  CHAT_INIT: 'chat-init',
  CHAT_IN_PROGRESS: 'chat-in-progress',
  AUTOCOMPOLETE: 'chat-autocomplete',
  COMPLETED: 'chat-completed',
  Error: 'chat-error',

  EDIT_ACTION_START: 'chat-edit-action-start',
  EDIT_ACTION_IN_PROGRESS: 'chat-edit-action-in-progress',
  EDIT_ACTION_COMPLETED: 'chat-edit-action-completed',

  /** How the backend chose to answer: `{ intent, query, documentTitle, binder }`. */
  ROUTE: 'chat-route',
  /**
   * What a notes search found: `{ results: [{ title, score }], passages, elapsedMs }`.
   * `results` is one entry per note; `passages` every passage given to the model.
   */
  SOURCES: 'chat-sources',
  /** Codex entries given to the model: `{ entities: [{ name, path, kind, full }] }`. */
  CODEX: 'chat-codex',
};

const LLM_INVOKE = {
  CHAT: 'run_chat',
  CANCEL_CHAT: 'cancel_chat',
};

const CANCELLED_SUFFIX = '\n\nCancelled by user.';

/** Prior messages sent with each request; the backend trims them further. */
const HISTORY_MESSAGES = 6;

/**
 * @typedef {'user' | 'assistant'} MessageRole
 */

/**
 * @typedef {object} MessageRoute
 * @property {'search_notes' | 'current_document' | 'general'} intent
 * @property {string} query - What was searched for, when intent is `search_notes`.
 * @property {string | null} documentTitle - The open document, if any.
 * @property {string | null} [binder] - The binder a notes search was limited to; null means all notes.
 */

/**
 * @typedef {object} Message
 * @property {MessageRole} role - The role of the message sender.
 * @property {string} content - The text content of the message.
 * @property {MessageRoute} [route] - How the assistant decided to answer.
 * @property {{ title: string, score: number }[]} [references] - Notes a search drew on.
 * @property {Passage[]} [passages] - Every passage a search gave the model.
 * @property {number} [searchMs] - How long the search took.
 * @property {CodexRef[]} [codex] - Codex entries the reply was given.
 */

/**
 * A codex entry given to the model for a reply.
 * @typedef {object} CodexRef
 * @property {string} name
 * @property {string} path
 * @property {import('$lib/runes/codex.svelte.js').EntityKind} kind
 * @property {boolean} full - The whole sheet, rather than only its summary.
 */

/**
 * A passage a notes search handed to the model, as shown in the chat.
 * @typedef {object} Passage
 * @property {string} title - Note path, e.g. `Novel/Chapter 3.md`.
 * @property {string} section - Headings above it joined with " › ", or "".
 * @property {number} startLine
 * @property {number} endLine
 * @property {number} similarity - Cosine similarity to the question, 0–1.
 * @property {number | null} rerankScore - Reranker relevance, 0–1, when it ran.
 * @property {string[]} foundBy - `"meaning"` and/or `"keywords"`.
 * @property {string} excerpt
 */

/**
 * @typedef {{ title: string, content: string }} OpenDocument
 */

/**
 * Manages the state and communication for an LLM chat interface in a Tauri app.
 *
 * There is a single chat surface: every message goes through `sendMessage`, and the
 * backend decides whether it's a notes search, a question about the open document, or
 * plain chat, and answers accordingly.
 */
export class LlmManager {
  /** @type string | null - unique worker ID **/
  workerId = $state(null);

  /** @type string | null - Edit Action Type **/
  editActionType = $state(null);

  /** @type string | null - Edit Action Response **/
  editActionContent = $state(null);

  /** @type boolean - indicates if edit action is in progress **/
  editActionInProgress = $state(false);

  /** @type Message[] - array of messages **/
  messages = $state([]);

  /** @type boolean - loading state **/
  isLoading = $state(false);

  /** @type string | null - error message **/
  error = $state(null);

  /** @type {Function[]} - array of unlisten functions **/
  unlisteners = $state([]);

  /**
   * Subscribes to the backend's streaming events. Safe to call again: listeners are
   * only registered once, so tokens aren't appended twice.
   */
  async setup() {
    if (this.unlisteners.length === 0) {
      await this._registerListeners();
    }
  }

  /** @returns {Message | undefined} the in-flight assistant reply, if the last message is one */
  _lastAssistantMessage() {
    const lastMessage = this.messages[this.messages.length - 1];
    return lastMessage?.role === 'assistant' ? lastMessage : undefined;
  }

  async _registerListeners() {
    this.unlisteners.push(
      await listen(LLM_EVENTS.CHAT_INIT, (response) => {
        if (response.event === 'chat-in-progress') {
          this.isLoading = true;
        }
      })
    );

    this.unlisteners.push(
      await listen(LLM_EVENTS.EDIT_ACTION_START, (response) => {
        if (response.event === 'chat-edit-action-start') {
          this.editActionInProgress = true;
          this.editActionContent = '';
        }
      })
    );

    this.unlisteners.push(
      await listen(LLM_EVENTS.AUTOCOMPOLETE, (event) => {
        const lastMessage = this._lastAssistantMessage();
        if (lastMessage) {
          lastMessage.content += /** @type {string} */ (event.payload.response);
        }
      })
    );

    this.unlisteners.push(
      await listen(LLM_EVENTS.ROUTE, (event) => {
        const lastMessage = this._lastAssistantMessage();
        if (lastMessage) {
          lastMessage.route = event.payload;
        }
      })
    );

    this.unlisteners.push(
      await listen(LLM_EVENTS.SOURCES, (event) => {
        const lastMessage = this._lastAssistantMessage();
        if (lastMessage) {
          lastMessage.references = event.payload.results;
          lastMessage.passages = event.payload.passages ?? [];
          lastMessage.searchMs = event.payload.elapsedMs;
        }
      })
    );

    this.unlisteners.push(
      await listen(LLM_EVENTS.CODEX, (event) => {
        const lastMessage = this._lastAssistantMessage();
        if (lastMessage) {
          lastMessage.codex = event.payload.entities ?? [];
        }
      })
    );

    this.unlisteners.push(
      await listen(LLM_EVENTS.CHAT_IN_PROGRESS, (event) => {
        const lastMessage = this._lastAssistantMessage();
        if (lastMessage) {
          lastMessage.content += /** @type {string} */ (event.payload.content);
        }
      })
    );

    this.unlisteners.push(
      await listen(LLM_EVENTS.EDIT_ACTION_IN_PROGRESS, (event) => {
        const chunk = /** @type {string} */ (event.payload.content);
        this.editActionContent = this.editActionContent + chunk;
      })
    );

    // Listener for when the stream is complete
    this.unlisteners.push(
      await listen(LLM_EVENTS.COMPLETED, (response) => {
        if (response.event === 'chat-completed') {
          this.isLoading = false;
        }
      })
    );

    // Listener for when the edit action is complete
    this.unlisteners.push(
      await listen(LLM_EVENTS.EDIT_ACTION_COMPLETED, (response) => {
        if (response.event === 'chat-edit-action-completed') {
          this.editActionInProgress = false;
        }
      })
    );

    // Listener for errors
    this.unlisteners.push(
      await listen(LLM_EVENTS.Error, (response) => {
        console.error('LLM Error:', response.payload.message);
        this.error = `An error occurred: ${response.payload.message}`;
        this.isLoading = false;
        this.editActionInProgress = false;
        this.workerId = null;

        // Clear any dangling "Thinking..." bubble left by the failed request so the UI
        // doesn't get stuck showing an infinite spinner.
        const lastMessage = this._lastAssistantMessage();
        if (lastMessage && lastMessage.content === '') {
          this.messages.pop();
        }
        if (this.editActionContent === '') {
          this.editActionContent = null;
        }

        toast.error('AI request failed', response.payload.message);
      })
    );
  }

  /**
   * Sends a message along with the last few turns and the open document. The backend
   * decides whether to search notes, answer from the document, or just chat.
   * Prefix with `/search`, `/doc` or `/chat` to choose explicitly. Searches stay in the
   * open document's binder; `/search-all` searches every note.
   * @param {string} prompt The user's message.
   * @param {OpenDocument | null} [document] The open document, if any.
   * @returns {Promise<void>}
   */
  async sendMessage(prompt, document = null) {
    if (this.isLoading || !prompt.trim()) {
      return;
    }

    const history = this.messages
      .filter((m) => m.content.trim() && !m.content.endsWith(CANCELLED_SUFFIX))
      .slice(-HISTORY_MESSAGES)
      .map(({ role, content }) => ({ role, content }));

    this.isLoading = true;
    this.error = null;

    this.messages.push({ role: 'user', content: prompt });
    this.messages.push({ role: 'assistant', content: '' });

    try {
      /** @type {string} processId */
      this.workerId = await invoke(LLM_INVOKE.CHAT, {
        message: prompt,
        mode: 'Normal',
        context: {
          history,
          documentTitle: document?.title ?? null,
          documentContent: document?.content ?? null,
          codexExclude: [...codexChat.exclude],
          codexPin: [...codexChat.pin],
        },
      });
    } catch (e) {
      console.error(e);
      this.error = `An error occurred: ${e}`;
      this.isLoading = false;
      this.messages.splice(-2, 2);
      toast.error('Could not send message', e);
    }
  }

  /**
   * Regenerates the assistant reply for the exchange ending at `assistantIndex`
   * by re-sending the user prompt just before it. Only the latest exchange can
   * be retried.
   * @param {number} assistantIndex
   * @param {OpenDocument | null} [document]
   * @returns {Promise<void>}
   */
  async retryMessage(assistantIndex, document = null) {
    if (this.isLoading) return;
    const isLast = assistantIndex === this.messages.length - 1;
    const user = this.messages[assistantIndex - 1];
    if (!isLast || !user || user.role !== 'user') return;

    const prompt = user.content;
    this.messages.splice(assistantIndex - 1, 2);
    await this.sendMessage(prompt, document);
  }

  /**
   * Sends an edit action instruction to the Rust backend to modify an existing message.
   * @param {string} originalMessage The original message to be edited.
   * @param {string} editInstruction The instruction for editing the message.
   * @returns {Promise<void>}
   */
  async sendEditActionMessage(originalMessage, editInstruction) {
    if (this.editActionInProgress || !editInstruction.trim()) {
      return;
    }
    this.editActionType = editInstruction;
    this.editActionInProgress = true;

    try {
      /** @type {string} processId */
      this.workerId = await invoke(LLM_INVOKE.CHAT, {
        message: originalMessage,
        editAction: editInstruction,
        mode: 'EditAction',
        // The open document's title tells the backend which binder's codex to use.
        context: { documentTitle: memoryManager.context.fileName || null },
      });
    } catch (e) {
      console.error(e);
      this.error = `An error occurred: ${e}`;
      this.editActionInProgress = false;
    }
  }

  /**
   * Cancels the ongoing LLM message generation.
   * @returns {Promise<void>}
   */
  async cancelMessage() {
    if (this.workerId) {
      let status = await invoke(LLM_INVOKE.CANCEL_CHAT, { jobId: this.workerId });
      if (status) {
        this.isLoading = false;
        this.editActionInProgress = false;
        this.workerId = null;

        const lastMessage = this._lastAssistantMessage();
        if (lastMessage) {
          lastMessage.content += CANCELLED_SUFFIX;
        }

        if (this.editActionContent !== null) {
          this.editActionContent += CANCELLED_SUFFIX;
          this.newEditActionSession();
        }
      }
    }
  }

  /**
   * @public
   * Starts a new conversation. History lives only in `messages`, so clearing it is enough.
   */
  newSession() {
    this.messages = [];
    this.error = null;
    codexChat.reset();
  }

  /**
   * @public
   * Clear edit action state and start a new edit action session
   */
  newEditActionSession() {
    this.editActionType = null;
    this.editActionContent = null;
  }

  /**
   * Cleans up the event listeners. Call this when the component is destroyed.
   */
  destroy() {
    this.unlisteners.forEach((unlisten) => unlisten());
    this.unlisteners = [];
  }
}

export const llmManager = new LlmManager();
