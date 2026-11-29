import { pairDelete, pairGet, pairPost } from "@/lib/api";

export const runtime = "nodejs";

export async function GET(request: Request): Promise<Response> {
  return pairGet(request);
}

export async function POST(request: Request): Promise<Response> {
  return pairPost(request);
}

export async function DELETE(request: Request): Promise<Response> {
  return pairDelete(request);
}
