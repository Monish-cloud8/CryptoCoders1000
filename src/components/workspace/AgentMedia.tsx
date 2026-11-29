import { AuthorizedMedia } from "./AuthorizedMedia";
import type { ChatMediaReference } from "../../workspace/chatMedia";

export function AgentMediaGallery({
  media,
}: {
  media: ReadonlyArray<ChatMediaReference>;
}) {
  if (media.length === 0) return null;
  return (
    <div className="agent-media" data-count={media.length} aria-label="Generated media">
      {media.map((item) => (
        <figure className="agent-media__item" key={`${item.kind}:${item.source}`}>
          {item.kind === "image" ? (
            <AuthorizedMedia
              className="agent-media__preview agent-media__preview--image"
              source={item.source}
              name={item.name}
            />
          ) : (
            <AuthorizedMedia
              className="agent-media__preview agent-media__preview--video"
              source={item.source}
              kind="video"
              name={item.name}
            />
          )}
          <figcaption className="agent-media__caption">
            <span>{item.name}</span>
            <small>{item.kind === "image" ? "Generated image" : "Generated video"}</small>
          </figcaption>
        </figure>
      ))}
    </div>
  );
}
