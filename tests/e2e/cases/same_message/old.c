void log_error(int level, const char *msg);

int clamp_percent(int v)
{
  if (v > 100) {
    log_error(3, "value too large");
    return 100;
  }
  return v;
}
