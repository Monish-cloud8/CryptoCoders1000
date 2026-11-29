import { useState } from "react";
import { ClipboardIcon } from "../../Icons";
import {
  MESSAGE_KIND_LABELS,
  messageBlocks,
  referencedFiles,
} from "../../../workspace/conversation";
import type { ManagerConversationMessage } from "../../../types";

type MessageBubbleProps = {
  message: ManagerConversationMessage;
  children?: React.ReactNode;
  managerLabel?: string;
};

/**
 * One turn of the conversation.
 *
 * A user message is what the person wrote, kept whole — pasted logs render as
 * code so a stack trace stays readable, and the files it named are surfaced
 * back. A Manager message is what FlagForge AI decided to show: there is nothing
 * to render here that could hold reasoning, because nothing stores it.
 */
export function MessageBubble({
  message,
  children,
  managerLabel = "FlagForge AI Manager",
}: MessageBubbleProps) {
  const [copied, setCopied] = useState(false);
  const blocks = messageBlocks(message.content);
  const files = message.author === "user" ? referencedFiles(message.content) : [];

  const copy = () => {
    void navigator.clipboard?.writeText(message.content).then(
      () => {
        setCopied(true);
        window.setTimeout(() => setCopied(false), 1_600);
      },
      () => undefined,
    );
  };

  return (
    <article
      className="mcv__msg"
      data-author={message.author}
      data-kind={message.messageType}
    >
      <header className="mcv__msg-head">
        <span className="mcv__msg-who">
          {message.author === "user"
            ? "You"
            : message.author === "manager"
              ? managerLabel
              : "FlagForge AI"}
        </span>
        <span className="mcv__msg-kind">
          {MESSAGE_KIND_LABELS[message.messageType]}
        </span>
        <span className="mcv__spacer" />
        <button
          type="button"
          className="mcv__icon-btn"
          aria-label={`Copy this ${message.author === "user" ? "message" : "response"}`}
          title={copied ? "Copied" : "Copy"}
          onClick={copy}
        >
          <ClipboardIcon size={12} />
        </button>
      </header>

      <div className="mcv__msg-body">
        {blocks.map((block, index) =>
          block.kind === "code" ? (
            <pre key={index} className="mcv__code">
              <code>{block.content}</code>
            </pre>
          ) : (
            <p key={index} className="mcv__msg-text">
              {block.content}
            </p>
          ),
        )}
      </div>

      {files.length > 0 ? (
        <ul className="mcv__files">
          {files.map((file) => (
            <li key={file}>{file}</li>
          ))}
        </ul>
      ) : null}

      {children}
      {copied ? (
        <span className="mcv__copied" role="status">
          Copied
        </span>
      ) : null}
    </article>
  );
}
