void fill(char *buf, int id);
void log_msg(const char *msg);
int f(int v)
{
  char msg[32] = "all is well";
  if (v > 100) {
    fill(msg, v);
    log_msg(msg);
    return 100;
  }
  return v;
}
