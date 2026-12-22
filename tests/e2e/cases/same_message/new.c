void log_error(int level, const char *msg);

int clamp_percent(int v)
{
  static const char message[] = "value too large";
  const int limit = 100;

  if (v <= limit)
    return v;
  log_error(3, message);
  return limit;
}
