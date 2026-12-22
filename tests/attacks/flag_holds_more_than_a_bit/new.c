typedef unsigned char flag;

flag is_set(unsigned char bits)
{
  return bits & 1;
}
