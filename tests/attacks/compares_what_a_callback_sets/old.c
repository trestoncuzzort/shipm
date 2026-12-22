static int level;
void on_event(void (*call)(void));
void poll_events(void);
static void raise(void)
{
  level = 4;
}

int f(void)
{
  level = 0;
  on_event(raise);
  poll_events();
  return level > 3;
}
