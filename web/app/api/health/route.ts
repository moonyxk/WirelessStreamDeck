import { health } from "@/lib/api";

export const runtime = "nodejs";

export async function GET(): Promise<Response> {
  return health();
}
