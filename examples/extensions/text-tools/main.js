function upper(ctx) {
  const text = String(ctx.query || "").toUpperCase();
  kestrel.copy(text);
  kestrel.notify("Text Tools", "Copied uppercase text");
  return { message: "Uppercased and copied" };
}

function reverse(ctx) {
  const text = Array.from(String(ctx.query || "")).reverse().join("");
  kestrel.copy(text);
  kestrel.log("reversed " + text);
  return { message: "Reversed and copied" };
}
