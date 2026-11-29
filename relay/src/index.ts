import { DeviceRoom, type Env } from "./device-room";
import { validDeviceId } from "./auth";
import { PROTOCOL_VERSION } from "./control-contract";
import { relayRoomURL } from "./relay-url";

export { DeviceRoom };

export default {
  async fetch(request: Request, env: Env): Promise<Response> {
    const url = new URL(request.url);
    if (url.pathname === "/health") {
      return Response.json({
        ok: true,
        service: "proofstack-remote-relay",
        protocolVersion: PROTOCOL_VERSION,
      });
    }
    if (url.pathname.startsWith("/ws/")) {
      if (request.headers.get("Upgrade")?.toLowerCase() !== "websocket") {
        return new Response("WebSocket upgrade required", { status: 426 });
      }
      const deviceId = decodeURIComponent(url.pathname.slice("/ws/".length));
      if (!validDeviceId(deviceId))
        return new Response("Invalid device", { status: 400 });
      const id = env.DEVICE_ROOMS.idFromName(deviceId);
      const room = env.DEVICE_ROOMS.get(id);
      const roomUrl = relayRoomURL(request.url, deviceId);
      return room.fetch(new Request(roomUrl, request));
    }
    return new Response("Proofstack Remote Relay V1", { status: 200 });
  },
} satisfies ExportedHandler<Env>;
