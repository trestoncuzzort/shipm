void put(const char *text, int more);

void send_all(int more)
{
  put("user\0admin=1", more);
}
