extern volatile unsigned pin;

void pulse(void)
{
  pin = 1;
  pin = 0;
}
