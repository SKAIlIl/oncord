export const DEFAULT_SIGNALING_URL = "https://oncord-signaling.oncord.workers.dev";

export interface DirectoryNode {
  node_id: string;
  username: string;
  display_name: string;
  endpoint_url?: string | null;
  updated_at: number;
}

export interface DirectoryInvite {
  code: string;
  host_node_id: string;
  guild_name: string;
  endpoint_url?: string | null;
  expires_at: number;
}

export async function registerNodeOnDirectory(
  payload: {
    node_id: string;
    username: string;
    display_name: string;
    endpoint_url?: string;
  },
  baseUrl = DEFAULT_SIGNALING_URL
): Promise<{ ok: boolean; node_id: string; updated_at: number }> {
  const res = await fetch(`${baseUrl}/api/v1/nodes/register`, {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify(payload),
  });
  if (!res.ok) {
    throw new Error(`Không thể đăng ký danh bạ signaling (${res.status})`);
  }
  return res.json();
}

export async function resolveUserNode(
  username: string,
  baseUrl = DEFAULT_SIGNALING_URL
): Promise<DirectoryNode> {
  const res = await fetch(
    `${baseUrl}/api/v1/nodes/by-username/${encodeURIComponent(username.trim())}`
  );
  if (!res.ok) {
    throw new Error("Không tìm thấy người dùng trên danh bạ Oncord.");
  }
  return res.json();
}

export async function createShortInvite(
  payload: {
    host_node_id: string;
    guild_name: string;
    endpoint_url?: string;
    ttl_hours?: number;
  },
  baseUrl = DEFAULT_SIGNALING_URL
): Promise<DirectoryInvite> {
  const res = await fetch(`${baseUrl}/api/v1/invites`, {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify(payload),
  });
  if (!res.ok) {
    throw new Error(`Không thể tạo mã mời ngắn gọn (${res.status})`);
  }
  return res.json();
}

export async function resolveShortInvite(
  code: string,
  baseUrl = DEFAULT_SIGNALING_URL
): Promise<DirectoryInvite> {
  const res = await fetch(
    `${baseUrl}/api/v1/invites/${encodeURIComponent(code.trim().toUpperCase())}`
  );
  if (!res.ok) {
    throw new Error("Mã mời không tồn tại hoặc đã hết hạn.");
  }
  return res.json();
}
