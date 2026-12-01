export function capabilityLabels(capabilities: string[]): string[] {
  if (capabilities.length === 0 || capabilities.includes("none")) {
    return ["Isoliert"];
  }
  return capabilities.map((capability) => {
    if (capability === "input") return "Tastatureingabe";
    if (capability === "storage") return "Plugin-Speicher";
    if (capability.startsWith("net:")) {
      return `Netzwerk: ${capability.slice(4)}`;
    }
    if (capability.startsWith("app-bridge:")) {
      return `App-Bridge: ${capability.slice(11)}`;
    }
    return capability;
  });
}
