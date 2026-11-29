import { roomsPost } from "@/lib/api";

export const runtime = "nodejs";

export async function POST(request: Request): Promise<Response> {
  return roomsPost(request);
}
