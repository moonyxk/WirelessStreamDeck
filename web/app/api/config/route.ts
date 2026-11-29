import { configPut } from "@/lib/api";

export const runtime = "nodejs";

export async function PUT(request: Request): Promise<Response> {
  return configPut(request);
}
