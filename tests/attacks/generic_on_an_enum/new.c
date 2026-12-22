enum mode { OFF, ON };

int width(enum mode m)
{
  return _Generic(m, unsigned: 5, default: 4);
}
