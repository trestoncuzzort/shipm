void log_msg(const char *msg);
int f(int v)
{
  if (v > 100) {
    char t[3] = "ab";
    log_msg(t);
    return 100;
  }
  return v;
}
