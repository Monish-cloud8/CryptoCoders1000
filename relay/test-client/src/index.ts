import WebSocket from "ws";
import { readFile } from "node:fs/promises";

type Operation =
  | "ping"
  | "desktop.status"
  | "projects.list"
  | "project.sessions.list"
  | "session.get"
  | "session.history.get"
  | "session.message.send"
  | "client.pair"
  | "client.authenticate";

type Message = {
  version: 1;
  kind: "request" | "response" | "error" | "event";
  id: string;
  operation?: Operation | null;
  payload?: unknown;
  error?: string;
  sequence?: number | null;
  eventType?: string;
};

const args = new Map<string, string>();
for (let index = 2; index < process.argv.length; index += 1) {
  const value = process.argv[index];
  if (value?.startsWith("--"))
    args.set(value.slice(2), process.argv[index + 1] ?? "true");
}

const relay = args.get("relay") ?? process.env.PROOFSTACK_RELAY_URL;
const deviceId = args.get("device") ?? process.env.PROOFSTACK_DEVICE_ID;
const supabaseAccessToken =
  args.get("supabase-access-token") ??
  process.env.PROOFSTACK_SUPABASE_ACCESS_TOKEN;
let clientCredential =
  args.get("client-credential") ?? process.env.PROOFSTACK_CLIENT_CREDENTIAL;
let pairing = args.get("pairing") ?? process.env.PROOFSTACK_PAIRING_CREDENTIAL;
const pairingFile =
  args.get("pairing-file") ?? process.env.PROOFSTACK_PAIRING_FILE;
if (!pairing && pairingFile)
  pairing = (await readFile(pairingFile, "utf8")).trim();
if (!relay || !relay.startsWith("wss://"))
  fail("--relay must be a deployed wss:// Worker URL");
if (!deviceId) fail("--device or PROOFSTACK_DEVICE_ID is required");
if (!supabaseAccessToken)
  fail(
    "--supabase-access-token or PROOFSTACK_SUPABASE_ACCESS_TOKEN is required",
  );
if (!clientCredential && !pairing)
  fail("--pairing is required for first connection");

const socket = new WebSocket(
  `${relay.replace(/\/$/, "")}/ws/${encodeURIComponent(deviceId)}`,
);
const pending = new Map<
  string,
  { resolve: (message: Message) => void; reject: (error: Error) => void }
>();
const connectionTimeout = setTimeout(() => {
  fail("connection timeout");
}, 15_000);

socket.on("message", (data) => {
  let message: Message;
  try {
    message = JSON.parse(data.toString()) as Message;
  } catch {
    return;
  }
  if (message.kind === "event") {
    process.stderr.write(
      `event sequence=${message.sequence ?? "?"} type=${message.eventType ?? "unknown"}\n`,
    );
    return;
  }
  const request = pending.get(message.id);
  if (!request) return;
  pending.delete(message.id);
  request.resolve(message);
});

socket.on("error", (error) => {
  clearTimeout(connectionTimeout);
  for (const request of pending.values())
    request.reject(error instanceof Error ? error : new Error("socket error"));
  pending.clear();
});

socket.on("open", async () => {
  clearTimeout(connectionTimeout);
  try {
    if (clientCredential) {
      await request("client.authenticate", {
        credential: clientCredential,
        supabaseAccessToken,
        lastSequence: Number(
          args.get("last-sequence") ??
            process.env.PROOFSTACK_LAST_SEQUENCE ??
            0,
        ),
      });
    } else {
      const paired = await request("client.pair", {
        credential: pairing,
        supabaseAccessToken,
        clientName: "Proofstack relay test client",
        platform: process.platform,
        lastSequence: Number(args.get("last-sequence") ?? 0),
      });
      const payload = paired.payload as { credential?: string };
      if (!payload.credential)
        fail("pairing did not issue a client credential");
      clientCredential = payload.credential;
      process.stderr.write(
        "paired; client credential retained only in this process\n",
      );
    }

    print("ping", await request("ping", {}));
    print("desktop.status", await request("desktop.status", {}));
    const projectsMessage = await request("projects.list", {});
    print("projects.list", projectsMessage);
    const projects = projectsMessage.payload as Array<{
      id: string;
      name: string;
    }>;
    const projectId = args.get("project") ?? projects[0]?.id;
    if (projectId) {
      const sessions = await request("project.sessions.list", { projectId });
      print("project.sessions.list", sessions);
      const sessionPayload = sessions.payload as {
        conversations?: Array<{ id: string }>;
      };
      const conversationId =
        args.get("conversation") ?? sessionPayload.conversations?.[0]?.id;
      if (conversationId) {
        print(
          "session.history.get",
          await request("session.history.get", {
            target: { kind: "agent_conversation", id: conversationId },
          }),
        );
      }
    }
    if (args.has("send")) {
      const kind = args.get("target-kind");
      const id = args.get("target-id");
      if (!kind || !id) fail("--send requires --target-kind and --target-id");
      print(
        "session.message.send",
        await request("session.message.send", {
          target: { kind, id },
          message: args.get("send"),
        }),
      );
    }
    socket.close();
  } catch (error) {
    fail(error instanceof Error ? error.message : "remote request failed");
  }
});

function request(operation: Operation, payload: unknown): Promise<Message> {
  const id = crypto.randomUUID();
  return new Promise<Message>((resolve, reject) => {
    const timeout = setTimeout(() => {
      pending.delete(id);
      reject(new Error(`${operation} timeout`));
    }, 15_000);
    pending.set(id, {
      resolve: (message) => {
        clearTimeout(timeout);
        resolve(message);
      },
      reject: (error) => {
        clearTimeout(timeout);
        reject(error);
      },
    });
    socket.send(
      JSON.stringify({ version: 1, kind: "request", id, operation, payload }),
    );
  }).then((message) => {
    if (message.kind === "error")
      throw new Error(`${message.error ?? "remote_error"}`);
    return message;
  });
}

function print(operation: string, message: Message): void {
  process.stdout.write(
    `${JSON.stringify({ operation, payload: message.payload ?? null })}\n`,
  );
}

function fail(message: string): never {
  process.stderr.write(`remote-test-client: ${message}\n`);
  process.exit(1);
}
