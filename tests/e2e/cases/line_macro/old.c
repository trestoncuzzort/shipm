void log_error(const char *file, int line, const char *msg);

int clamp_percent(int v)
{
  if (v > 100) {
    log_error(__FILE__, __LINE__, "too big");
    return 100;
  }
  return v;
}
