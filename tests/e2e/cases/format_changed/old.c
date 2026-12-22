void log_line(const char *format, ...);

int show_count(int count)
{
  log_line("count: %d", count);
  return count;
}
