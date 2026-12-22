static int mode;

static void open_door(void)
{
  mode = 1;
}

static void shut_door(void)
{
  mode = 2;
}

static void (*const actions[2])(void) = { open_door, shut_door };

int state(void)
{
  return mode;
}

void act(unsigned x)
{
  actions[~x & 1]();
}
